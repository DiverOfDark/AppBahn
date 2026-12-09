//! OpenID Connect with the authorization code flow and PKCE: the redirect to
//! the provider, the code exchange and the ID token's checks. The provider's
//! discovery document and keys are fetched when first needed, so the UI
//! starts while the provider is still down.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http_body_util::{BodyExt, Full};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use ring::digest::{SHA256, digest};
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tokio::sync::{OnceCell, RwLock};

use crate::config::Oidc;
use crate::jwt::{self, Expected, Jwks, Refused};
use crate::session::{LOGIN_TTL, Login, random_token};

type Body = Full<axum::body::Bytes>;

/// How long a request to the provider may take.
const TIMEOUT: Duration = Duration::from_secs(15);

/// The least time between two fetches of the key set, so tokens signed with
/// unknown keys cannot make the UI hammer the provider.
const KEYS_REFRESH: Duration = Duration::from_secs(30);

/// The endpoints of the provider's discovery document the UI uses.
#[derive(Clone, Debug, Deserialize)]
pub struct Discovery {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub jwks_uri: String,
}

/// The provider, and this UI as its client.
pub struct Provider {
    config: Oidc,
    redirect_uri: String,
    http: Client<HttpsConnector<HttpConnector>, Body>,
    discovery: OnceCell<Discovery>,
    keys: RwLock<(Jwks, Option<tokio::time::Instant>)>,
}

/// A checked ID token.
pub struct IdToken {
    pub raw: String,
    pub claims: Map<String, Value>,
    pub expires: i64,
}

#[derive(Deserialize)]
struct TokenResponse {
    id_token: Option<String>,
}

#[derive(Deserialize)]
struct ErrorResponse {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

impl Provider {
    pub fn new(config: Oidc, redirect_uri: String) -> Result<Arc<Provider>, String> {
        let tls = tls(config.ca_file.as_deref())?;
        let connector = hyper_rustls::HttpsConnectorBuilder::new()
            .with_tls_config(tls)
            .https_or_http()
            .enable_http1()
            .build();
        Ok(Arc::new(Provider {
            config,
            redirect_uri,
            http: Client::builder(TokioExecutor::new()).build(connector),
            discovery: OnceCell::new(),
            keys: RwLock::new((Jwks::default(), None)),
        }))
    }

    pub fn issuer(&self) -> &str {
        &self.config.issuer
    }

    /// The discovery document, fetched once.
    pub async fn discovery(&self) -> Result<&Discovery, String> {
        self.discovery
            .get_or_try_init(|| async {
                let url = self.config.discovery_url();
                let doc: Discovery = self.get(&url).await?;
                if doc.issuer != self.config.issuer {
                    return Err(format!(
                        "the provider at {url} names its issuer {}, not {}: set APPBAHN_OIDC_ISSUER to exactly the provider's issuer",
                        doc.issuer, self.config.issuer
                    ));
                }
                Ok(doc)
            })
            .await
    }

    /// A new sign-in attempt and the provider URL that starts it.
    pub async fn authorize(&self, return_to: &str, now: i64) -> Result<(String, Login), String> {
        let discovery = self.discovery().await?;
        let login = Login {
            state: random_token::<32>(),
            nonce: random_token::<32>(),
            verifier: random_token::<48>(),
            return_to: safe_return(return_to),
            expires: now + LOGIN_TTL,
        };
        let scope = self.config.scopes.join(" ");
        let challenge = challenge(&login.verifier);
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.config.client_id)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("scope", &scope)
            .append_pair("state", &login.state)
            .append_pair("nonce", &login.nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .finish();
        let separator = if discovery.authorization_endpoint.contains('?') {
            '&'
        } else {
            '?'
        };
        Ok((
            format!("{}{separator}{query}", discovery.authorization_endpoint),
            login,
        ))
    }

    /// Exchanges the code for tokens and checks the ID token.
    pub async fn exchange(&self, code: &str, login: &Login, now: i64) -> Result<IdToken, String> {
        let discovery = self.discovery().await?;
        let form = {
            let mut form = form_urlencoded::Serializer::new(String::new());
            form.append_pair("grant_type", "authorization_code")
                .append_pair("code", code)
                .append_pair("redirect_uri", &self.redirect_uri)
                .append_pair("client_id", &self.config.client_id)
                .append_pair("code_verifier", &login.verifier);
            if let Some(secret) = &self.config.client_secret {
                form.append_pair("client_secret", secret);
            }
            form.finish()
        };
        let response: TokenResponse = self.post(&discovery.token_endpoint, form).await?;
        let raw = response
            .id_token
            .ok_or("the provider returned no ID token; is the openid scope allowed?")?;
        let claims = self.verify(&raw).await?;
        let expires = jwt::validate(
            &claims,
            &Expected {
                issuer: &self.config.issuer,
                client_id: &self.config.client_id,
                nonce: &login.nonce,
                now,
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(IdToken {
            raw,
            claims,
            expires,
        })
    }

    /// Checks the token's signature, fetching the key set again when the
    /// token names a key it does not have.
    async fn verify(&self, token: &str) -> Result<Map<String, Value>, String> {
        {
            let keys = self.keys.read().await;
            match jwt::verify(token, &keys.0) {
                Err(Refused::UnknownKey) => {}
                other => return other.map_err(|e| e.to_string()),
            }
        }
        let mut keys = self.keys.write().await;
        let fresh = keys.1.is_some_and(|at| at.elapsed() < KEYS_REFRESH);
        if !fresh {
            let url = &self.discovery().await?.jwks_uri;
            *keys = (self.get(url).await?, Some(tokio::time::Instant::now()));
        }
        jwt::verify(token, &keys.0).map_err(|e| e.to_string())
    }

    async fn get<T: DeserializeOwned>(&self, url: &str) -> Result<T, String> {
        let request = axum::http::Request::get(url)
            .header("accept", "application/json")
            .body(Body::default())
            .map_err(|e| format!("{url}: {e}"))?;
        self.send(url, request).await
    }

    async fn post<T: DeserializeOwned>(&self, url: &str, form: String) -> Result<T, String> {
        let request = axum::http::Request::post(url)
            .header("accept", "application/json")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(form))
            .map_err(|e| format!("{url}: {e}"))?;
        self.send(url, request).await
    }

    async fn send<T: DeserializeOwned>(
        &self,
        url: &str,
        request: axum::http::Request<Body>,
    ) -> Result<T, String> {
        let exchange = async {
            let response = self
                .http
                .request(request)
                .await
                .map_err(|e| format!("cannot reach {url}: {}", chain(&e)))?;
            let status = response.status();
            let body = response
                .into_body()
                .collect()
                .await
                .map_err(|e| format!("{url}: {e}"))?
                .to_bytes();
            Ok::<_, String>((status, body))
        };
        let (status, body) = tokio::time::timeout(TIMEOUT, exchange)
            .await
            .map_err(|_| format!("{url} did not answer within {TIMEOUT:?}"))??;
        if !status.is_success() {
            let why = serde_json::from_slice::<ErrorResponse>(&body).map_or_else(
                |_| String::from_utf8_lossy(&body).chars().take(300).collect(),
                |e| match e.error_description {
                    Some(d) => format!("{}: {d}", e.error),
                    None => e.error,
                },
            );
            return Err(format!("{url} answered {status}: {why}"));
        }
        serde_json::from_slice(&body).map_err(|e| format!("{url} answered with bad JSON: {e}"))
    }
}

/// The PKCE S256 challenge of a verifier.
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest(&SHA256, verifier.as_bytes()))
}

/// A path on this site to return to: anything else, such as another site,
/// returns to the start page. Only printable ASCII is kept, because browsers
/// drop tabs and newlines from a `Location` and treat `\\` as `/`: either
/// could turn the path into another site's address.
pub fn safe_return(path: &str) -> String {
    let same_origin = path.starts_with('/')
        && !path.starts_with("//")
        && path.bytes().all(|b| b.is_ascii_graphic() && b != b'\\');
    if same_origin {
        path.to_owned()
    } else {
        "/".to_owned()
    }
}

/// The name to show for the person: `name`, else `preferred_username`, else
/// `email`.
pub fn display_name(claims: &Map<String, Value>) -> Option<String> {
    ["name", "preferred_username", "email"]
        .iter()
        .filter_map(|c| claims.get(*c).and_then(Value::as_str))
        .map(str::trim)
        .find(|v| !v.is_empty())
        .map(str::to_owned)
}

/// The TLS settings for the provider: the system's roots, or Mozilla's built
/// into the binary when the system has none, and those in `ca_file`.
fn tls(ca_file: Option<&Path>) -> Result<rustls::ClientConfig, String> {
    let mut roots = system_roots(rustls_native_certs::load_native_certs().certs);
    if let Some(path) = ca_file {
        let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .collect::<Result<_, _>>()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if certs.is_empty() {
            return Err(format!("{} holds no certificate", path.display()));
        }
        for cert in certs {
            roots
                .add(cert)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth())
}

/// The roots in `certs`, the system's, or Mozilla's built into the binary
/// when there are none, as in an image that holds only the binary. A system
/// certificate rustls cannot parse is skipped, as browsers do.
fn system_roots(certs: Vec<CertificateDer<'static>>) -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    roots.add_parsable_certificates(certs);
    if roots.is_empty() {
        roots.add_parsable_certificates(webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().cloned());
    }
    roots
}

/// An error with its sources, which name the actual cause.
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(e) = source {
        text.push_str(": ");
        text.push_str(&e.to_string());
        source = e.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn without_system_roots_the_built_in_ones_are_trusted() {
        let roots = system_roots(Vec::new());
        assert!(roots.len() > 100, "{} roots", roots.len());
    }

    #[test]
    fn system_roots_replace_the_built_in_ones() {
        let one = webpki_root_certs::TLS_SERVER_ROOT_CERTS[0].clone();
        assert_eq!(system_roots(vec![one]).len(), 1);
        let unparsable = CertificateDer::from(vec![0u8; 8]);
        assert!(system_roots(vec![unparsable]).len() > 100);
    }

    #[test]
    fn the_pkce_challenge_is_the_rfc_7636_example() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn only_paths_on_this_site_are_returned_to() {
        assert_eq!(safe_return("/catalog?x=1"), "/catalog?x=1");
        assert_eq!(safe_return("https://evil.example.com/"), "/");
        assert_eq!(safe_return("//evil.example.com/"), "/");
        assert_eq!(safe_return("/\\evil.example.com"), "/");
        for sneaky in [
            "/\t/evil.example.com/",
            "/\n/evil.example.com",
            "/\r//evil",
            "/ /evil",
        ] {
            assert_eq!(safe_return(sneaky), "/", "{sneaky:?}");
        }
        assert_eq!(safe_return("/\u{7f}/evil.example.com"), "/");
        assert_eq!(safe_return("/caf\u{e9}"), "/");
    }

    #[test]
    fn the_name_is_name_then_preferred_username_then_email() {
        let claims = |v: Value| v.as_object().cloned().expect("an object");
        let all = claims(json!({"name": "Alice", "preferred_username": "alice", "email": "a@x"}));
        assert_eq!(display_name(&all).as_deref(), Some("Alice"));
        let no_name = claims(json!({"name": " ", "preferred_username": "alice", "email": "a@x"}));
        assert_eq!(display_name(&no_name).as_deref(), Some("alice"));
        let email = claims(json!({"email": "a@x"}));
        assert_eq!(display_name(&email).as_deref(), Some("a@x"));
        assert_eq!(display_name(&claims(json!({}))), None);
    }

    /// A provider on a local port that publishes `issuer(base)` as its
    /// issuer; returns the base URL.
    async fn fake_provider(issuer: fn(&str) -> String) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let base = format!("http://{}", listener.local_addr().expect("an address"));
        let doc = json!({
            "issuer": issuer(&base),
            "authorization_endpoint": format!("{base}/auth"),
            "token_endpoint": format!("{base}/token"),
            "jwks_uri": format!("{base}/keys"),
        });
        let app = axum::Router::new().route(
            "/dex/.well-known/openid-configuration",
            axum::routing::get(move || async move { axum::Json(doc) }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await });
        base
    }

    fn provider(issuer: String) -> Arc<Provider> {
        Provider::new(
            Oidc {
                issuer,
                client_id: "appbahn".into(),
                client_secret: None,
                ca_file: None,
                scopes: vec!["openid".into()],
            },
            "http://localhost/auth/callback".into(),
        )
        .expect("a provider")
    }

    #[tokio::test]
    async fn an_issuer_with_a_trailing_slash_is_kept_for_its_tokens() {
        let base = fake_provider(|base| format!("{base}/dex/")).await;
        let slash = provider(format!("{base}/dex/"));
        slash.discovery().await.expect("the provider is accepted");
        // ID tokens are checked against the issuer exactly as configured.
        assert_eq!(slash.issuer(), format!("{base}/dex/"));
        let no_slash = provider(format!("{base}/dex"));
        let err = no_slash.discovery().await.expect_err("another issuer");
        assert!(err.contains("set APPBAHN_OIDC_ISSUER"), "{err}");
    }

    #[tokio::test]
    async fn an_unreachable_provider_is_named_in_the_error() {
        let provider = Provider::new(
            Oidc {
                issuer: "http://127.0.0.1:1".into(),
                client_id: "appbahn".into(),
                client_secret: None,
                ca_file: None,
                scopes: vec!["openid".into()],
            },
            "http://localhost/auth/callback".into(),
        )
        .expect("a provider");
        let err = provider.authorize("/", 0).await.expect_err("no provider");
        assert!(err.contains("cannot reach http://127.0.0.1:1"), "{err}");
    }
}
