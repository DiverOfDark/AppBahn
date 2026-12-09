//! Checking an ID token: its signature against the provider's published
//! keys, then the claims OpenID Connect requires of it.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{self, RsaPublicKeyComponents, UnparsedPublicKey};
use serde::Deserialize;
use serde_json::{Map, Value};

/// A public key from the provider's JWKS document.
#[derive(Clone, Debug, Deserialize)]
pub struct Jwk {
    pub kty: String,
    #[serde(default)]
    pub kid: Option<String>,
    #[serde(default)]
    pub alg: Option<String>,
    #[serde(default, rename = "use")]
    pub use_: Option<String>,
    // RSA
    #[serde(default)]
    pub n: Option<String>,
    #[serde(default)]
    pub e: Option<String>,
    // EC
    #[serde(default)]
    pub crv: Option<String>,
    #[serde(default)]
    pub x: Option<String>,
    #[serde(default)]
    pub y: Option<String>,
}

/// The provider's key set.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Jwks {
    pub keys: Vec<Jwk>,
}

/// Why a token was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not three base64url parts with JSON header and payload.
    Malformed(String),
    /// No published key has the token's key ID and algorithm; the key set
    /// may be out of date.
    UnknownKey,
    /// A key matched, and the signature does not.
    BadSignature,
    /// The signature is good, a claim is not.
    Claim(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Malformed(why) => write!(f, "the ID token is malformed: {why}"),
            Refused::UnknownKey => write!(f, "the ID token is signed with an unknown key"),
            Refused::BadSignature => write!(f, "the ID token's signature does not match"),
            Refused::Claim(why) => write!(f, "the ID token {why}"),
        }
    }
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
}

/// Checks the token's signature against `keys` and returns its claims.
pub fn verify(token: &str, keys: &Jwks) -> Result<Map<String, Value>, Refused> {
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(sig), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Refused::Malformed("not three parts".into()));
    };
    let decode = |part: &str, what: &str| {
        URL_SAFE_NO_PAD
            .decode(part)
            .map_err(|e| Refused::Malformed(format!("{what}: {e}")))
    };
    let header: Header = serde_json::from_slice(&decode(header, "header")?)
        .map_err(|e| Refused::Malformed(format!("header: {e}")))?;
    let claims: Map<String, Value> = serde_json::from_slice(&decode(payload, "payload")?)
        .map_err(|e| Refused::Malformed(format!("payload: {e}")))?;
    let sig = decode(sig, "signature")?;
    let signed = &token[..token.rfind('.').unwrap_or_default()];

    let candidates = keys
        .keys
        .iter()
        .filter(|k| header.kid.is_none() || k.kid == header.kid);
    let mut matched = false;
    for key in candidates {
        if key.alg.as_deref().is_some_and(|a| a != header.alg)
            || key.use_.as_deref().is_some_and(|u| u != "sig")
        {
            continue;
        }
        match check(&header.alg, key, signed.as_bytes(), &sig) {
            Some(true) => return Ok(claims),
            Some(false) => matched = true,
            None => {}
        }
    }
    Err(if matched {
        Refused::BadSignature
    } else {
        Refused::UnknownKey
    })
}

/// Whether the signature verifies under the key; `None` when the key cannot
/// make this algorithm's signatures.
fn check(alg: &str, key: &Jwk, message: &[u8], sig: &[u8]) -> Option<bool> {
    let b64 = |v: &Option<String>| v.as_deref().and_then(|s| URL_SAFE_NO_PAD.decode(s).ok());
    match (alg, key.kty.as_str()) {
        ("RS256" | "RS384" | "RS512" | "PS256" | "PS384" | "PS512", "RSA") => {
            let params: &signature::RsaParameters = match alg {
                "RS256" => &signature::RSA_PKCS1_2048_8192_SHA256,
                "RS384" => &signature::RSA_PKCS1_2048_8192_SHA384,
                "RS512" => &signature::RSA_PKCS1_2048_8192_SHA512,
                "PS256" => &signature::RSA_PSS_2048_8192_SHA256,
                "PS384" => &signature::RSA_PSS_2048_8192_SHA384,
                _ => &signature::RSA_PSS_2048_8192_SHA512,
            };
            let (n, e) = (b64(&key.n)?, b64(&key.e)?);
            Some(
                RsaPublicKeyComponents { n: &n, e: &e }
                    .verify(params, message, sig)
                    .is_ok(),
            )
        }
        ("ES256" | "ES384", "EC") => {
            let (params, crv): (&signature::EcdsaVerificationAlgorithm, _) = match alg {
                "ES256" => (&signature::ECDSA_P256_SHA256_FIXED, "P-256"),
                _ => (&signature::ECDSA_P384_SHA384_FIXED, "P-384"),
            };
            if key.crv.as_deref() != Some(crv) {
                return None;
            }
            let mut point = vec![4u8];
            point.extend(b64(&key.x)?);
            point.extend(b64(&key.y)?);
            Some(
                UnparsedPublicKey::new(params, point)
                    .verify(message, sig)
                    .is_ok(),
            )
        }
        _ => None,
    }
}

/// What the claims of an ID token must say.
pub struct Expected<'a> {
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub nonce: &'a str,
    /// Seconds since the Unix epoch.
    pub now: i64,
}

/// How far clocks may disagree, in seconds.
const LEEWAY: i64 = 60;

/// Checks the claims OpenID Connect requires: issuer, audience, expiry and
/// nonce. Returns the token's expiry.
pub fn validate(claims: &Map<String, Value>, expected: &Expected) -> Result<i64, Refused> {
    let claim = |why: &str| Refused::Claim(why.to_owned());
    if claims.get("iss").and_then(Value::as_str) != Some(expected.issuer) {
        return Err(Refused::Claim(format!(
            "comes from issuer {}, not {}",
            claims.get("iss").unwrap_or(&Value::Null),
            expected.issuer
        )));
    }
    let audiences: Vec<&str> = match claims.get("aud") {
        Some(Value::String(a)) => vec![a.as_str()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    if !audiences.contains(&expected.client_id) {
        return Err(Refused::Claim(format!(
            "is not meant for the client {}",
            expected.client_id
        )));
    }
    if audiences.len() > 1 && claims.get("azp").and_then(Value::as_str) != Some(expected.client_id)
    {
        return Err(claim("has several audiences and another authorized party"));
    }
    let exp = claims
        .get("exp")
        .and_then(Value::as_i64)
        .ok_or_else(|| claim("has no expiry"))?;
    if exp + LEEWAY < expected.now {
        return Err(claim("has expired"));
    }
    if claims.get("nonce").and_then(Value::as_str) != Some(expected.nonce) {
        return Err(claim("does not carry the nonce of this sign-in"));
    }
    Ok(exp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
    use serde_json::json;

    /// A P-256 key and its JWK.
    fn key(kid: &str) -> (EcdsaKeyPair, Jwk) {
        let rng = SystemRandom::new();
        let pkcs8 =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).expect("a key");
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
            .expect("a key pair");
        let point = pair.public_key().as_ref();
        let jwk = Jwk {
            kty: "EC".into(),
            kid: Some(kid.into()),
            alg: Some("ES256".into()),
            use_: Some("sig".into()),
            n: None,
            e: None,
            crv: Some("P-256".into()),
            x: Some(URL_SAFE_NO_PAD.encode(&point[1..33])),
            y: Some(URL_SAFE_NO_PAD.encode(&point[33..])),
        };
        (pair, jwk)
    }

    fn sign(pair: &EcdsaKeyPair, kid: &str, claims: &Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(json!({"alg": "ES256", "kid": kid}).to_string());
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let signed = format!("{header}.{payload}");
        let sig = pair
            .sign(&SystemRandom::new(), signed.as_bytes())
            .expect("a signature");
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref()))
    }

    fn claims() -> Value {
        json!({
            "iss": "https://idp.example.com",
            "aud": "appbahn",
            "exp": 2_000_000_000,
            "nonce": "n-1",
            "email": "alice@example.com",
        })
    }

    fn expected(now: i64) -> Expected<'static> {
        Expected {
            issuer: "https://idp.example.com",
            client_id: "appbahn",
            nonce: "n-1",
            now,
        }
    }

    #[test]
    fn a_token_signed_by_a_published_key_verifies() {
        let (pair, jwk) = key("k1");
        let (_, other) = key("k2");
        let keys = Jwks {
            keys: vec![other, jwk],
        };
        let token = sign(&pair, "k1", &claims());
        let got = verify(&token, &keys).expect("verified");
        assert_eq!(got["email"], "alice@example.com");
        assert_eq!(validate(&got, &expected(1_900_000_000)), Ok(2_000_000_000));
    }

    #[test]
    fn a_changed_token_or_an_unknown_key_is_refused() {
        let (pair, jwk) = key("k1");
        let keys = Jwks { keys: vec![jwk] };
        let token = sign(&pair, "k1", &claims());
        let mut parts: Vec<&str> = token.split('.').collect();
        let forged = URL_SAFE_NO_PAD.encode(
            json!({"iss": "https://idp.example.com", "aud": "appbahn", "exp": 2_000_000_000, "nonce": "n-1", "email": "mallory@example.com"})
                .to_string(),
        );
        parts[1] = &forged;
        assert_eq!(verify(&parts.join("."), &keys), Err(Refused::BadSignature));

        let (stranger, _) = key("k9");
        let token = sign(&stranger, "k9", &claims());
        assert_eq!(verify(&token, &keys), Err(Refused::UnknownKey));
        assert!(matches!(verify("a.b", &keys), Err(Refused::Malformed(_))));
    }

    #[test]
    fn an_rs256_token_verifies_against_its_modulus_and_exponent() {
        // A throwaway 2048-bit key, used only by this test.
        let pair = signature::RsaKeyPair::from_pkcs8(include_bytes!("testdata/rsa-test-key.pk8"))
            .expect("an RSA key");
        let public = signature::RsaPublicKeyComponents::<Vec<u8>>::from(pair.public());
        let jwk = Jwk {
            kty: "RSA".into(),
            kid: Some("r1".into()),
            alg: None,
            use_: None,
            n: Some(URL_SAFE_NO_PAD.encode(&public.n)),
            e: Some(URL_SAFE_NO_PAD.encode(&public.e)),
            crv: None,
            x: None,
            y: None,
        };
        let header = URL_SAFE_NO_PAD.encode(json!({"alg": "RS256", "kid": "r1"}).to_string());
        let signed = format!("{header}.{}", URL_SAFE_NO_PAD.encode(claims().to_string()));
        let mut sig = vec![0; pair.public().modulus_len()];
        pair.sign(
            &signature::RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            signed.as_bytes(),
            &mut sig,
        )
        .expect("a signature");
        let token = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(&sig));
        let keys = Jwks { keys: vec![jwk] };
        assert_eq!(verify(&token, &keys).expect("verified")["aud"], "appbahn");
    }

    #[test]
    fn the_claims_must_name_this_issuer_client_and_sign_in() {
        let check = |patch: Value, now: i64| {
            let mut c = claims();
            for (k, v) in patch.as_object().expect("an object") {
                c[k] = v.clone();
            }
            validate(c.as_object().expect("an object"), &expected(now))
        };
        assert!(check(json!({}), 1_900_000_000).is_ok());
        assert!(check(json!({"iss": "https://evil.example.com"}), 0).is_err());
        assert!(check(json!({"aud": "other"}), 0).is_err());
        assert!(check(json!({"aud": ["other", "appbahn"]}), 0).is_err());
        assert!(check(json!({"aud": ["other", "appbahn"], "azp": "appbahn"}), 0).is_ok());
        assert!(check(json!({"nonce": "n-2"}), 0).is_err());
        assert!(check(json!({}), 2_000_000_000 + LEEWAY + 1).is_err());
    }
}
