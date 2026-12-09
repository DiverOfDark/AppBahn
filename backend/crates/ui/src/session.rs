//! Sessions without server state: everything a session needs lives in a
//! cookie, sealed with AES-256-GCM under the UI's session key, so any replica
//! with the same key, or the same replica after a restart, reads it.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The cookie of a signed-in person's session.
pub const SESSION_COOKIE: &str = "appbahn_session";

/// The prefix of the cookie that carries one sign-in attempt to the
/// callback; the attempt's state follows it, so attempts in several tabs do
/// not overwrite each other.
pub const LOGIN_COOKIE: &str = "appbahn_login_";

/// How long a sign-in attempt may take, in seconds.
pub const LOGIN_TTL: i64 = 600;

/// Seals and opens cookie values.
pub struct Sealer {
    key: LessSafeKey,
    rng: SystemRandom,
}

impl Sealer {
    pub fn new(key: &[u8; 32]) -> Sealer {
        let key = UnboundKey::new(&AES_256_GCM, key).expect("a 32-byte key");
        Sealer {
            key: LessSafeKey::new(key),
            rng: SystemRandom::new(),
        }
    }

    /// A sealer with a new random key.
    pub fn random() -> Sealer {
        Sealer::new(&random_bytes::<32>())
    }

    /// Seals `value` as JSON; `purpose` binds it to one cookie, so a value
    /// sealed for one cookie never opens as another.
    pub fn seal<T: Serialize>(&self, purpose: &str, value: &T) -> String {
        let mut data = serde_json::to_vec(value).expect("a session serialises");
        let mut nonce = [0u8; NONCE_LEN];
        self.rng.fill(&mut nonce).expect("the system's randomness");
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(purpose.as_bytes()),
                &mut data,
            )
            .expect("sealing never fails for small values");
        let mut out = nonce.to_vec();
        out.extend(data);
        URL_SAFE_NO_PAD.encode(out)
    }

    /// The value sealed for `purpose`, or `None` when the text was not
    /// sealed by this key for this purpose.
    pub fn open<T: DeserializeOwned>(&self, purpose: &str, text: &str) -> Option<T> {
        let bytes = URL_SAFE_NO_PAD.decode(text).ok()?;
        if bytes.len() < NONCE_LEN {
            return None;
        }
        let (nonce, sealed) = bytes.split_at(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let mut sealed = sealed.to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(purpose.as_bytes()), &mut sealed)
            .ok()?;
        serde_json::from_slice(plain).ok()
    }
}

/// `N` random bytes from the system.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    SystemRandom::new()
        .fill(&mut out)
        .expect("the system's randomness");
    out
}

/// A random URL-safe string of `N` bytes' entropy.
pub fn random_token<const N: usize>() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<N>())
}

/// Who signed in, as the API server sees them: the user the review of their
/// own token returned.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub struct User {
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Vec<String>>,
}

/// A signed-in session.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Session {
    /// The ID token, sent to the API server as the person's own credential.
    pub id_token: String,
    /// The name the top bar shows.
    pub name: String,
    /// The person as the API server sees them.
    pub user: User,
    /// When the ID token expires, in seconds since the Unix epoch.
    pub expires: i64,
}

/// One sign-in attempt, between the redirect to the provider and its
/// callback.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Login {
    pub state: String,
    pub nonce: String,
    /// The PKCE code verifier.
    pub verifier: String,
    /// The path to return to after signing in.
    pub return_to: String,
    pub expires: i64,
}

impl Login {
    /// The name of this attempt's cookie.
    pub fn cookie(&self) -> String {
        login_cookie(&self.state)
    }
}

/// The name of the cookie of the attempt with this state.
pub fn login_cookie(state: &str) -> String {
    let id: String = state.chars().take(16).collect();
    format!("{LOGIN_COOKIE}{id}")
}

/// The value of cookie `name` in a `Cookie` header.
pub fn cookie<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').find_map(|pair| {
        let (key, value) = pair.trim().split_once('=')?;
        (key == name).then_some(value)
    })
}

/// A `Set-Cookie` value: HTTP-only, sent on top-level navigations from other
/// sites (so the provider's redirect back carries it), secure over HTTPS.
pub fn set_cookie(name: &str, value: &str, path: &str, max_age: i64, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{name}={value}; Path={path}; Max-Age={max_age}; HttpOnly; SameSite=Lax{secure}")
}

/// A `Set-Cookie` value that removes the cookie.
pub fn clear_cookie(name: &str, path: &str, secure: bool) -> String {
    set_cookie(name, "", path, 0, secure)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session {
            id_token: "header.payload.signature".into(),
            name: "Alice".into(),
            user: User {
                username: "alice@example.com".into(),
                groups: vec!["system:authenticated".into()],
                ..User::default()
            },
            expires: 2_000_000_000,
        }
    }

    #[test]
    fn a_sealed_session_opens_with_the_same_key_after_a_restart() {
        let key = random_bytes::<32>();
        let sealed = Sealer::new(&key).seal(SESSION_COOKIE, &session());
        let opened: Session = Sealer::new(&key)
            .open(SESSION_COOKIE, &sealed)
            .expect("opens");
        assert_eq!(opened.user.username, "alice@example.com");
        assert_eq!(opened.name, "Alice");
    }

    #[test]
    fn a_session_does_not_open_with_another_key_purpose_or_change() {
        let sealer = Sealer::random();
        let sealed = sealer.seal(SESSION_COOKIE, &session());
        assert!(
            Sealer::random()
                .open::<Session>(SESSION_COOKIE, &sealed)
                .is_none()
        );
        assert!(sealer.open::<Session>("other", &sealed).is_none());
        let mut bytes = URL_SAFE_NO_PAD.decode(&sealed).expect("base64");
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let changed = URL_SAFE_NO_PAD.encode(bytes);
        assert!(sealer.open::<Session>(SESSION_COOKIE, &changed).is_none());
        assert!(sealer.open::<Session>(SESSION_COOKIE, "!!").is_none());
    }

    #[test]
    fn cookies_are_read_by_name_and_set_http_only() {
        let header = "theme=dark; appbahn_session=abc.def; other=1";
        assert_eq!(cookie(header, SESSION_COOKIE), Some("abc.def"));
        assert_eq!(cookie(header, "missing"), None);
        let set = set_cookie(SESSION_COOKIE, "v", "/", 60, true);
        assert_eq!(
            set,
            "appbahn_session=v; Path=/; Max-Age=60; HttpOnly; SameSite=Lax; Secure"
        );
        assert!(clear_cookie(SESSION_COOKIE, "/", false).contains("Max-Age=0"));
    }

    #[test]
    fn each_sign_in_attempt_has_its_own_cookie() {
        let a = login_cookie(&random_token::<32>());
        let b = login_cookie(&random_token::<32>());
        assert_ne!(a, b);
        assert!(a.starts_with(LOGIN_COOKIE));
    }
}
