//! The UI's settings, read from the environment.

use std::net::SocketAddr;
use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// Where the UI listens and is reached, the identity provider it signs people
/// in with, and the key its session cookies are sealed with.
#[derive(Clone, Debug)]
pub struct Config {
    /// The address the server listens on, `APPBAHN_UI_LISTEN`.
    pub listen: SocketAddr,
    /// The URL people open the UI at, `APPBAHN_UI_URL`: an origin, such as
    /// `https://appbahn.example.com`, which browsers also send in `Origin`. The sign-in callback is `<url>/auth/callback`.
    pub url: String,
    /// The identity provider.
    pub oidc: Oidc,
    /// The key session cookies are sealed with, `APPBAHN_UI_SESSION_KEY`:
    /// 32 bytes, base64. Without one, the UI makes a key at start, and
    /// sessions end when it restarts.
    pub session_key: Option<[u8; 32]>,
    /// Scripts the app's page loads before the app, `APPBAHN_UI_SCRIPTS`:
    /// addresses separated by spaces, each a path on the UI's host or an
    /// `http://` or `https://` URL.
    pub scripts: Vec<String>,
}

/// The OpenID Connect provider and this UI's client at it.
#[derive(Clone, Debug)]
pub struct Oidc {
    /// The issuer URL, `APPBAHN_OIDC_ISSUER`, exactly as the provider's ID
    /// tokens name it.
    pub issuer: String,
    /// The client ID, `APPBAHN_OIDC_CLIENT_ID`. The API server must accept
    /// it as an audience.
    pub client_id: String,
    /// The client secret, `APPBAHN_OIDC_CLIENT_SECRET`; none for a public
    /// client, which PKCE protects.
    pub client_secret: Option<String>,
    /// A PEM file of extra CA certificates to trust when talking to the
    /// provider, `APPBAHN_OIDC_CA_FILE`.
    pub ca_file: Option<PathBuf>,
    /// The scopes to ask for, `APPBAHN_OIDC_SCOPES`, separated by spaces.
    pub scopes: Vec<String>,
}

impl Oidc {
    /// The provider's discovery document: the issuer without a trailing
    /// slash, then `/.well-known/openid-configuration`.
    pub fn discovery_url(&self) -> String {
        format!(
            "{}/.well-known/openid-configuration",
            self.issuer.trim_end_matches('/')
        )
    }
}

const DEFAULT_LISTEN: &str = "0.0.0.0:8080";
const DEFAULT_SCOPES: &str = "openid email profile";

impl Config {
    /// Reads the settings with `var`, which returns a variable's value.
    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Result<Config, String> {
        let get = |name: &str| var(name).filter(|v| !v.trim().is_empty());
        let required = |name: &str| get(name).ok_or_else(|| format!("{name} is not set"));
        let listen = get("APPBAHN_UI_LISTEN")
            .unwrap_or_else(|| DEFAULT_LISTEN.to_owned())
            .parse()
            .map_err(|e| format!("APPBAHN_UI_LISTEN: {e}"))?;
        let url = required("APPBAHN_UI_URL")?.trim_end_matches('/').to_owned();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(format!(
                "APPBAHN_UI_URL must start with http:// or https://, not {url}"
            ));
        }
        let host = url.find("://").map_or(0, |i| i + 3);
        if url[host..].contains('/') {
            return Err(format!(
                "APPBAHN_UI_URL must be an origin without a path, not {url}"
            ));
        }
        // Kept exactly as written: ID tokens must name this issuer verbatim,
        // trailing slash included.
        let issuer = required("APPBAHN_OIDC_ISSUER")?.trim().to_owned();
        if !issuer.starts_with("https://") && !issuer.starts_with("http://") {
            return Err(format!("APPBAHN_OIDC_ISSUER must be a URL, not {issuer}"));
        }
        let scopes: Vec<String> = get("APPBAHN_OIDC_SCOPES")
            .unwrap_or_else(|| DEFAULT_SCOPES.to_owned())
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        if !scopes.iter().any(|s| s == "openid") {
            return Err("APPBAHN_OIDC_SCOPES must include openid".to_owned());
        }
        let scripts = get("APPBAHN_UI_SCRIPTS")
            .unwrap_or_default()
            .split_whitespace()
            .map(script)
            .collect::<Result<Vec<_>, _>>()?;
        let session_key = match get("APPBAHN_UI_SESSION_KEY") {
            None => None,
            Some(text) => Some(session_key(&text)?),
        };
        Ok(Config {
            listen,
            url,
            oidc: Oidc {
                issuer,
                client_id: required("APPBAHN_OIDC_CLIENT_ID")?,
                client_secret: get("APPBAHN_OIDC_CLIENT_SECRET"),
                ca_file: get("APPBAHN_OIDC_CA_FILE").map(PathBuf::from),
                scopes,
            },
            session_key,
            scripts,
        })
    }

    /// Whether the UI is reached over HTTPS, so its cookies are `Secure`.
    pub fn secure(&self) -> bool {
        self.url.starts_with("https://")
    }

    /// Where the provider sends people back to after they sign in.
    pub fn redirect_uri(&self) -> String {
        format!("{}/auth/callback", self.url)
    }
}

/// A script's address, when it is a path on the UI's host or an HTTP(S) URL
/// with nothing that could end the tag it goes in.
fn script(address: &str) -> Result<String, String> {
    let shaped = address.starts_with('/') && !address.starts_with("//")
        || address.starts_with("https://")
        || address.starts_with("http://");
    let plain = !address.contains(['"', '\'', '<', '>', '`', '&']);
    if shaped && plain {
        Ok(address.to_owned())
    } else {
        Err(format!(
            "APPBAHN_UI_SCRIPTS: {address} is not a path such as /tools.js or an http(s):// URL"
        ))
    }
}

fn session_key(text: &str) -> Result<[u8; 32], String> {
    let bytes = STANDARD
        .decode(text.trim())
        .map_err(|e| format!("APPBAHN_UI_SESSION_KEY is not base64: {e}"))?;
    bytes.try_into().map_err(|b: Vec<u8>| {
        format!(
            "APPBAHN_UI_SESSION_KEY must be 32 bytes, not {}; make one with `openssl rand -base64 32`",
            b.len()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config(vars: &[(&str, &str)]) -> Result<Config, String> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Config::from_env(|name| vars.get(name).cloned())
    }

    const MINIMAL: [(&str, &str); 3] = [
        ("APPBAHN_UI_URL", "https://ui.example.com/"),
        ("APPBAHN_OIDC_ISSUER", "https://idp.example.com/dex/"),
        ("APPBAHN_OIDC_CLIENT_ID", "appbahn"),
    ];

    #[test]
    fn three_settings_are_enough() {
        let c = config(&MINIMAL).expect("a config");
        assert_eq!(c.listen.to_string(), "0.0.0.0:8080");
        assert_eq!(c.url, "https://ui.example.com");
        assert_eq!(c.redirect_uri(), "https://ui.example.com/auth/callback");
        assert!(c.secure());
        assert_eq!(c.oidc.issuer, "https://idp.example.com/dex/");
        assert_eq!(
            c.oidc.discovery_url(),
            "https://idp.example.com/dex/.well-known/openid-configuration"
        );
        assert_eq!(c.oidc.scopes, ["openid", "email", "profile"]);
        assert!(c.oidc.client_secret.is_none());
        assert!(c.session_key.is_none());
        assert!(c.scripts.is_empty());
    }

    #[test]
    fn scripts_are_paths_or_urls_in_order() {
        let mut vars = MINIMAL.to_vec();
        vars.push((
            "APPBAHN_UI_SCRIPTS",
            " /tools/a.js  https://cdn.example.com/b.js ",
        ));
        let c = config(&vars).expect("a config");
        assert_eq!(c.scripts, ["/tools/a.js", "https://cdn.example.com/b.js"]);
        for wrong in [
            "tools.js",
            "//cdn.example.com/a.js",
            "javascript:alert(1)",
            "/a.js\"><script>alert(1)</script>",
        ] {
            vars.pop();
            vars.push(("APPBAHN_UI_SCRIPTS", wrong));
            let err = config(&vars).expect_err(wrong);
            assert!(err.contains("APPBAHN_UI_SCRIPTS"), "{err}");
        }
    }

    #[test]
    fn the_issuer_is_kept_as_written() {
        let mut vars = MINIMAL.to_vec();
        vars[1] = ("APPBAHN_OIDC_ISSUER", "https://idp.example.com/dex");
        let c = config(&vars).expect("a config");
        assert_eq!(c.oidc.issuer, "https://idp.example.com/dex");
        assert_eq!(
            c.oidc.discovery_url(),
            "https://idp.example.com/dex/.well-known/openid-configuration"
        );
    }

    #[test]
    fn the_url_is_an_origin() {
        let mut vars = MINIMAL.to_vec();
        vars[0] = ("APPBAHN_UI_URL", "http://127.0.0.1:8080");
        assert!(!config(&vars).expect("a config").secure());
        vars[0] = ("APPBAHN_UI_URL", "http://127.0.0.1:8080/appbahn");
        assert!(config(&vars).is_err());
    }

    #[test]
    fn a_missing_or_wrong_setting_is_named() {
        let err = config(&MINIMAL[..2]).expect_err("no client");
        assert!(err.contains("APPBAHN_OIDC_CLIENT_ID"), "{err}");

        let mut vars = MINIMAL.to_vec();
        vars.push(("APPBAHN_UI_SESSION_KEY", "c2hvcnQ="));
        let err = config(&vars).expect_err("a short key");
        assert!(err.contains("32 bytes, not 5"), "{err}");

        let mut vars = MINIMAL.to_vec();
        vars.push(("APPBAHN_OIDC_SCOPES", "email"));
        assert!(config(&vars).is_err());
    }

    #[test]
    fn a_session_key_is_32_bytes_of_base64() {
        let mut vars = MINIMAL.to_vec();
        let key = STANDARD.encode([7u8; 32]);
        vars.push(("APPBAHN_UI_SESSION_KEY", &key));
        let c = config(&vars).expect("a config");
        assert_eq!(c.session_key, Some([7u8; 32]));
    }
}
