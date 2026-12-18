//! The HTTP server: sign-in and sign-out, the app's API and websocket, and the
//! built web app. Every request but the sign-in flow, the health check, the
//! app's static assets and its signed-out page needs a session; without one,
//! the server sends the browser to the identity provider. A secret output is
//! revealed by reading its Secret from the API server as the person, never
//! with the UI's own credentials.
//!
//! The routes under `/api/` and `/auth/` and the OpenAPI document that
//! describes them come from one router, so none is served undescribed; the
//! web app's client is generated from that document.

use std::collections::BTreeSet;
use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use appbahn_api::{ResourceTemplate, is_dns_label as is_namespace};
use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, COOKIE, LOCATION, ORIGIN, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use k8s_openapi::api::authentication::v1::SelfSubjectReview;
use k8s_openapi::api::core::v1::Secret;
use kube::api::PostParams;
use kube::config::AuthInfo;
use kube::{Api, Client};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::openapi::OpenApi as Document;
use utoipa::{IntoParams, IntoResponses, OpenApi, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::access::{ClusterReviewer, Reviews};
use crate::cache::Cache;
use crate::catalog::{self, Catalog};
use crate::config::Config;
use crate::instances::{self, Instances};
use crate::oidc::{self, Provider};
use crate::session::{
    LOGIN_COOKIE, Login, SESSION_COOKIE, Sealer, Session, User, clear_cookie, cookie, login_cookie,
    set_cookie,
};

/// Browsers drop cookies larger than this.
const MAX_COOKIE: usize = 4000;

/// How often an open catalog is checked again without a change in the
/// cache, so a new permission shows without a reload; also the websocket's
/// keep-alive.
const RECHECK: Duration = Duration::from_secs(30);

/// Everything the handlers share.
pub struct App {
    pub config: Config,
    pub provider: Arc<Provider>,
    pub sealer: Sealer,
    pub cache: Cache,
    pub reviews: Reviews<ClusterReviewer>,
    /// The UI's own connection to the API server; requests as a person use
    /// a copy with their ID token instead of the UI's credentials.
    pub kube: kube::Config,
}

type Shared = State<Arc<App>>;

/// What the document says of the API as a whole, and the schemas no route's
/// body names: the websocket's messages.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "AppBahn UI",
        version = "private",
        description = "The API of AppBahn's web UI backend, for the web app built with it. It is private to the UI: its paths and types may change in any release.",
        license(name = "Elastic-2.0", identifier = "Elastic-2.0")
    ),
    components(schemas(Update))
)]
struct ApiDoc;

/// The routes under `/api/` and `/auth/` with their description: the server
/// and the document both come from here.
fn api() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(login))
        .routes(routes!(callback))
        .routes(routes!(logout))
        .routes(routes!(me))
        .routes(routes!(get_catalog))
        .routes(routes!(get_instances))
        .routes(routes!(reveal))
        .routes(routes!(manifest))
        .routes(routes!(watch))
}

/// The server's routes.
pub fn router(app: Arc<App>) -> Router {
    let (api, _) = api().split_for_parts();
    api.route("/healthz", get(|| async { "ok" }))
        .fallback(files)
        .with_state(app)
}

/// The OpenAPI document of the routes under `/api/` and `/auth/`.
pub fn openapi() -> Document {
    api().split_for_parts().1
}

/// The response to a request without a session.
#[derive(IntoResponses)]
#[response(
    status = 302,
    description = "No session: to the identity provider to sign in, then back.",
    headers(("Location" = String))
)]
struct SignIn;

/// Seconds since the Unix epoch.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

impl App {
    /// The request's session, when it carries a valid one.
    fn session(&self, headers: &HeaderMap) -> Option<Session> {
        let session: Session = headers
            .get_all(COOKIE)
            .iter()
            .filter_map(|h| h.to_str().ok())
            .find_map(|h| cookie(h, SESSION_COOKIE))
            .and_then(|value| self.sealer.open(SESSION_COOKIE, value))?;
        (session.expires > now()).then_some(session)
    }

    /// A client that reaches the API server as the person, with their own ID
    /// token.
    fn as_user(&self, id_token: &str) -> Result<Client, String> {
        let mut config = self.kube.clone();
        config.auth_info = AuthInfo {
            token: Some(id_token.to_owned().into()),
            ..AuthInfo::default()
        };
        Client::try_from(config).map_err(|e| format!("cannot reach the API server: {e}"))
    }

    fn cookie(&self, name: &str, value: &str, path: &str, max_age: i64) -> HeaderValue {
        header(&set_cookie(
            name,
            value,
            path,
            max_age,
            self.config.secure(),
        ))
    }

    fn clear(&self, name: &str, path: &str) -> HeaderValue {
        header(&clear_cookie(name, path, self.config.secure()))
    }

    /// Sends the browser to the provider to sign in, then back to
    /// `return_to`.
    async fn challenge(&self, return_to: &str) -> Response {
        match self.provider.authorize(return_to, now()).await {
            Ok((url, login)) => {
                let sealed = self.sealer.seal(LOGIN_COOKIE, &login);
                let cookie = self.cookie(
                    &login.cookie(),
                    &sealed,
                    "/auth/callback",
                    crate::session::LOGIN_TTL,
                );
                (
                    StatusCode::FOUND,
                    [(LOCATION, header(&url)), (SET_COOKIE, cookie)],
                )
                    .into_response()
            }
            Err(e) => {
                tracing::warn!(error = %e, "cannot start a sign-in");
                failed(&format!("Cannot start signing in: {e}"))
            }
        }
    }

    /// The catalog as the person may see it: every template when the
    /// cluster lets them list templates, else none, with the permission
    /// they lack.
    async fn catalog(&self, user: &User) -> Catalog {
        let _ = tokio::time::timeout(Duration::from_secs(10), self.cache.ready()).await;
        match self.reviews.check(user, &catalog::question()).await {
            Ok(answer) if answer.allowed => catalog::allowed(
                self.cache.templates().iter().map(AsRef::as_ref),
                self.cache.orphans(),
            ),
            Ok(answer) => catalog::denied(answer.reason),
            Err(e) => {
                tracing::warn!(error = %e, user = %user.username, "an access review failed");
                catalog::denied(e)
            }
        }
    }

    /// Whether the cluster lets the person do what `question` asks; a
    /// review that fails says no.
    async fn allowed(&self, user: &User, question: &crate::access::Question) -> bool {
        match self.reviews.check(user, question).await {
            Ok(answer) => answer.allowed,
            Err(e) => {
                tracing::warn!(error = %e, user = %user.username, "an access review failed");
                false
            }
        }
    }

    /// A namespace's instances as the person may see them: those of every
    /// kind they may list there, with the resources each uses that they may
    /// read, the grants and claims on each and the workloads each rendered,
    /// as far as they may list them.
    async fn instances(&self, user: &User, namespace: &str) -> Instances {
        let _ = tokio::time::timeout(Duration::from_secs(10), self.cache.ready()).await;
        let crds = self.cache.kinds();
        let questions: Vec<_> = crds
            .iter()
            .map(|crd| instances::question(crd, namespace))
            .collect();
        let answers =
            futures::future::join_all(questions.iter().map(|q| self.reviews.check(user, q))).await;
        let templates = self.cache.templates();
        let mut kinds = Vec::new();
        let mut denied = Vec::new();
        for ((crd, question), answer) in crds.iter().zip(&questions).zip(answers) {
            match answer {
                Ok(a) if a.allowed => kinds.push(instances::Kind {
                    crd,
                    template: templates
                        .iter()
                        .find(|t| t.spec.crd.crd_name() == *crd)
                        .map(AsRef::as_ref),
                    instances: self.cache.instances(crd),
                }),
                Ok(_) => denied.push(question.permission()),
                Err(e) => {
                    tracing::warn!(error = %e, user = %user.username, "an access review failed");
                    denied.push(question.permission());
                }
            }
        }
        let namespaces = match self
            .reviews
            .check(user, &instances::namespaces_question())
            .await
        {
            Ok(a) if a.allowed => self.cache.namespaces(),
            _ => Vec::new(),
        };
        let questions = instances::workload_questions(
            namespace,
            &kinds,
            &self.cache,
            self.cache.certificates_served(),
        );
        let answers =
            futures::future::join_all(questions.iter().map(|q| self.allowed(user, q))).await;
        let lacking: BTreeSet<String> = questions
            .iter()
            .zip(answers)
            .filter(|(_, allowed)| !allowed)
            .map(|(q, _)| q.permission())
            .collect();
        let mut list = instances::list(namespace, kinds, &self.cache, &lacking);
        for instance in &mut list {
            for dependency in &mut instance.dependencies {
                if let Some(crd) = &dependency.crd {
                    let at = dependency.namespace.as_deref().unwrap_or(namespace);
                    let question = instances::question(crd, at);
                    dependency.readable = self.allowed(user, &question).await;
                }
            }
            let shareable = templates
                .iter()
                .any(|t| t.spec.crd.crd_name() == instance.crd && t.spec.tenancy.is_some());
            if shareable {
                let question = instances::sharing_question("resourcegrants", namespace);
                if !self.allowed(user, &question).await {
                    instance.grants.clear();
                    instance.grants_denied = Some(question.permission());
                }
                let question = instances::sharing_question("resourceclaims", namespace);
                if !self.allowed(user, &question).await {
                    instance.claims.clear();
                    instance.claims_denied = Some(question.permission());
                }
            } else {
                // Only an instance whose template has a tenancy can be
                // shared; the others show none, whatever names them.
                instance.grants.clear();
                instance.claims.clear();
            }
            let Some(secret) = &instance.binding_secret else {
                continue;
            };
            if !instance.outputs.iter().any(|o| o.secret) {
                continue;
            }
            let question = instances::reveal_question(namespace, secret);
            let allowed = self.allowed(user, &question).await;
            instance.reveal = Some(instances::Reveal {
                allowed,
                permission: question.permission(),
            });
        }
        Instances {
            namespace: namespace.to_owned(),
            namespaces,
            instances: list,
            denied,
        }
    }
}

fn header(value: &str) -> HeaderValue {
    HeaderValue::from_str(value).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// The signed-out page, showing why signing in failed.
fn failed(message: &str) -> Response {
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("error", message)
        .finish();
    redirect(&format!("/signed-out?{query}"))
}

fn redirect(to: &str) -> Response {
    (StatusCode::SEE_OTHER, [(LOCATION, header(to))]).into_response()
}

/// A request's session, or the response that sends the browser to sign in.
async fn require(app: &App, headers: &HeaderMap, return_to: &str) -> Result<Session, Response> {
    match app.session(headers) {
        Some(session) => Ok(session),
        None => Err(app.challenge(return_to).await),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct LoginQuery {
    /// The path to return to after signing in; `/` without one.
    #[serde(default, rename = "return")]
    return_to: Option<String>,
}

/// Starts signing in: sends the browser to the identity provider, which
/// sends it back to `/auth/callback`.
#[utoipa::path(
    get,
    path = "/auth/login",
    params(LoginQuery),
    responses(
        (status = 302, description = "To the identity provider, with the sign-in attempt in a cookie.", headers(("Location" = String))),
        (status = 303, description = "To the signed-out page, when the identity provider cannot be reached.", headers(("Location" = String))),
    )
)]
async fn login(State(app): Shared, Query(q): Query<LoginQuery>) -> Response {
    app.challenge(q.return_to.as_deref().unwrap_or("/")).await
}

/// What the identity provider sends the browser back with.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct CallbackQuery {
    /// The authorization code to exchange for an ID token.
    code: Option<String>,
    /// The sign-in attempt's state.
    state: Option<String>,
    /// The provider's error, when it refused the sign-in.
    error: Option<String>,
    /// The provider's description of its error.
    error_description: Option<String>,
}

/// Finishes signing in: on success, sets the session cookie.
#[utoipa::path(
    get,
    path = "/auth/callback",
    params(CallbackQuery),
    responses(
        (status = 303, description = "Signed in: back to the path the sign-in started from, with the session cookie. Failed: to the signed-out page, with why in its `error` parameter.", headers(("Location" = String))),
    )
)]
async fn callback(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> Response {
    let state = q.state.unwrap_or_default();
    let name = login_cookie(&state);
    let outcome = sign_in(&app, &headers, &state, q.code, q.error, q.error_description).await;
    let clear_login = app.clear(&name, "/auth/callback");
    match outcome {
        Ok((session, return_to)) => {
            let sealed = app.sealer.seal(SESSION_COOKIE, &session);
            if sealed.len() > MAX_COOKIE {
                let mut response = failed(&format!(
                    "The session is {} bytes, more than a browser keeps in a cookie; have the identity provider put fewer claims, such as groups, in the ID token.",
                    sealed.len()
                ));
                response.headers_mut().append(SET_COOKIE, clear_login);
                return response;
            }
            let max_age = session.expires - now();
            tracing::info!(user = %session.user.username, "signed in");
            let mut response = redirect(&return_to);
            let headers = response.headers_mut();
            headers.append(
                SET_COOKIE,
                app.cookie(SESSION_COOKIE, &sealed, "/", max_age),
            );
            headers.append(SET_COOKIE, clear_login);
            response
        }
        Err(e) => {
            tracing::warn!(error = %e, "a sign-in failed");
            let mut response = failed(&e);
            response.headers_mut().append(SET_COOKIE, clear_login);
            response
        }
    }
}

/// Finishes a sign-in: checks the attempt, exchanges the code and asks the
/// API server who the token names.
async fn sign_in(
    app: &App,
    headers: &HeaderMap,
    state: &str,
    code: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
) -> Result<(Session, String), String> {
    if let Some(error) = error {
        return Err(format!(
            "The identity provider refused the sign-in: {}",
            error_description.unwrap_or(error)
        ));
    }
    let name = login_cookie(state);
    let login: Login = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .find_map(|h| cookie(h, &name))
        .and_then(|value| app.sealer.open(LOGIN_COOKIE, value))
        .filter(|l: &Login| l.state == state && l.expires > now())
        .ok_or("This sign-in expired or was started in another browser; sign in again.")?;
    let code = code.ok_or("The identity provider sent no code.")?;
    let token = app
        .provider
        .exchange(&code, &login, now())
        .await
        .map_err(|e| format!("Signing in failed: {e}"))?;
    let user = who_am_i(app, &token.raw).await?;
    let name = oidc::display_name(&token.claims).unwrap_or_else(|| user.username.clone());
    Ok((
        Session {
            id_token: token.raw,
            name,
            user,
            expires: token.expires,
        },
        login.return_to,
    ))
}

/// The person as the API server sees their token, which also proves the API
/// server accepts it.
async fn who_am_i(app: &App, id_token: &str) -> Result<User, String> {
    let client = app.as_user(id_token)?;
    let review = Api::<SelfSubjectReview>::all(client)
        .create(&PostParams::default(), &SelfSubjectReview::default())
        .await
        .map_err(|e| match e {
            kube::Error::Api(status) if status.code == 401 => format!(
                "The API server at {} did not accept your ID token (401 Unauthorized): configure it to trust the issuer {} with the audience {}.",
                app.kube.cluster_url,
                app.provider.issuer(),
                app.config.oidc.client_id
            ),
            other => format!("Cannot ask the API server who you are: {other}"),
        })?;
    let info = review
        .status
        .and_then(|s| s.user_info)
        .ok_or("The API server did not say who you are.")?;
    Ok(User {
        username: info.username.unwrap_or_default(),
        uid: info.uid,
        groups: info.groups.unwrap_or_default(),
        extra: info.extra.unwrap_or_default().into_iter().collect(),
    })
}

/// Signs out: clears the session cookie.
#[utoipa::path(
    post,
    path = "/auth/logout",
    responses(
        (status = 303, description = "To the signed-out page, with the session cookie cleared.", headers(("Location" = String))),
        (status = 403, description = "The request comes from another origin than the UI's."),
    )
)]
async fn logout(State(app): Shared, headers: HeaderMap) -> Response {
    if !same_origin(&app, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = redirect("/signed-out");
    response
        .headers_mut()
        .append(SET_COOKIE, app.clear(SESSION_COOKIE, "/"));
    response
}

/// Whether a browser request comes from the UI's own pages: a request with an
/// `Origin` must name the UI's.
fn same_origin(app: &App, headers: &HeaderMap) -> bool {
    headers
        .get(ORIGIN)
        .is_none_or(|o| o.as_bytes() == app.config.url.as_bytes())
}

/// The person signed in.
#[derive(Serialize, ToSchema)]
struct Me<'a> {
    /// The name the top bar shows.
    name: &'a str,
    /// The user the API server knows them as.
    username: &'a str,
    /// The groups the API server knows them in.
    groups: &'a [String],
}

/// The person signed in.
#[utoipa::path(
    get,
    path = "/api/me",
    responses(
        (status = 200, body = Me, description = "The person signed in."),
        SignIn,
    )
)]
async fn me(State(app): Shared, headers: HeaderMap) -> Response {
    match require(&app, &headers, "/").await {
        Ok(s) => Json(Me {
            name: &s.name,
            username: &s.user.username,
            groups: &s.user.groups,
        })
        .into_response(),
        Err(r) => r,
    }
}

/// The catalog as the person may see it.
#[utoipa::path(
    get,
    path = "/api/catalog",
    responses(
        (status = 200, body = Catalog, description = "The catalog as the person may see it."),
        SignIn,
    )
)]
async fn get_catalog(State(app): Shared, headers: HeaderMap) -> Response {
    match require(&app, &headers, "/").await {
        Ok(s) => Json(app.catalog(&s.user).await).into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct NamespaceQuery {
    /// A namespace's name.
    #[serde(default)]
    namespace: Option<String>,
}

/// A namespace's instances as the person may see them.
#[utoipa::path(
    get,
    path = "/api/instances",
    params(NamespaceQuery),
    responses(
        (status = 200, body = Instances, description = "The namespace's instances as the person may see them."),
        (status = 400, body = String, content_type = "text/plain", description = "No namespace, or not a namespace's name."),
        SignIn,
    )
)]
async fn get_instances(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<NamespaceQuery>,
) -> Response {
    let session = match require(&app, &headers, "/").await {
        Ok(s) => s,
        Err(r) => return r,
    };
    match q.namespace.filter(|n| is_namespace(n)) {
        Some(namespace) => Json(app.instances(&session.user, &namespace).await).into_response(),
        None => text(
            StatusCode::BAD_REQUEST,
            "name a namespace: ?namespace=<name>".to_owned(),
        ),
    }
}

/// The template as the API server returns it to the person, in YAML: read
/// with their own token, so their RBAC decides.
#[utoipa::path(
    get,
    path = "/api/templates/{name}/manifest",
    params(("name" = String, Path, description = "The template's name.")),
    responses(
        (status = 200, body = String, content_type = "text/plain", description = "The template in YAML, without its managed fields."),
        (status = 403, body = String, content_type = "text/plain", description = "The API server's message: the person may not read the template. Any other error status of the API server comes the same way."),
        (status = 404, body = String, content_type = "text/plain", description = "The API server's message: no such template."),
        (status = 500, body = String, content_type = "text/plain", description = "The template cannot be written as YAML."),
        (status = 502, body = String, content_type = "text/plain", description = "The API server cannot be reached."),
        SignIn,
    )
)]
async fn manifest(State(app): Shared, headers: HeaderMap, Path(name): Path<String>) -> Response {
    let session = match require(&app, &headers, "/").await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let client = match app.as_user(&session.id_token) {
        Ok(c) => c,
        Err(e) => return text(StatusCode::BAD_GATEWAY, e),
    };
    match Api::<ResourceTemplate>::all(client).get(&name).await {
        Ok(mut template) => {
            template.metadata.managed_fields = None;
            match serde_saphyr::to_string(&template) {
                Ok(yaml) => text(StatusCode::OK, yaml),
                Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            }
        }
        Err(e) => api_error(e),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct SecretQuery {
    /// The Secret's namespace.
    namespace: String,
    /// The Secret's name.
    name: String,
    /// The key whose value to read.
    key: String,
}

/// One key of a Secret, read from the API server with the person's own
/// token, so their RBAC decides; never cached, never logged.
#[utoipa::path(
    get,
    path = "/api/secret",
    params(SecretQuery),
    responses(
        (status = 200, body = String, content_type = "text/plain", description = "The value, decoded; never cached.", headers(("Cache-Control" = String, description = "`no-store`."))),
        (status = 400, body = String, content_type = "text/plain", description = "A parameter is missing, or names no namespace or Secret."),
        (status = 403, body = String, content_type = "text/plain", description = "The API server's message: the person may not read the Secret. Any other error status of the API server comes the same way."),
        (status = 404, body = String, content_type = "text/plain", description = "No such Secret, or it has no such key."),
        (status = 502, body = String, content_type = "text/plain", description = "The API server cannot be reached."),
        SignIn,
    )
)]
async fn reveal(State(app): Shared, headers: HeaderMap, Query(q): Query<SecretQuery>) -> Response {
    let session = match require(&app, &headers, "/").await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !is_namespace(&q.namespace) || q.name.is_empty() || q.name.contains('/') {
        return text(
            StatusCode::BAD_REQUEST,
            "name a namespace, a Secret and a key".to_owned(),
        );
    }
    let client = match app.as_user(&session.id_token) {
        Ok(c) => c,
        Err(e) => return text(StatusCode::BAD_GATEWAY, e),
    };
    let secret = match Api::<Secret>::namespaced(client, &q.namespace)
        .get(&q.name)
        .await
    {
        Ok(secret) => secret,
        Err(e) => return api_error(e),
    };
    let Some(value) = secret.data.unwrap_or_default().remove(&q.key) else {
        return text(
            StatusCode::NOT_FOUND,
            format!("the Secret {} has no key {:?}", q.name, q.key),
        );
    };
    let mut response = text(
        StatusCode::OK,
        String::from_utf8_lossy(&value.0).into_owned(),
    );
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The API server's status and message, or 502 when it cannot be reached.
fn api_error(error: kube::Error) -> Response {
    match error {
        kube::Error::Api(status) => text(
            StatusCode::from_u16(status.code).unwrap_or(StatusCode::BAD_GATEWAY),
            status.message,
        ),
        e => text(
            StatusCode::BAD_GATEWAY,
            format!("Cannot reach the API server: {e}"),
        ),
    }
}

fn text(status: StatusCode, body: String) -> Response {
    (
        status,
        [(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        )],
        body,
    )
        .into_response()
}

/// The live catalog, and with `?namespace=` that namespace's instances: a
/// message with each on connecting and after every change the person may
/// see.
#[utoipa::path(
    get,
    path = "/api/watch",
    params(NamespaceQuery),
    responses(
        (status = 101, description = "The websocket. Each text message is an `Update`: the catalog on connecting and after it changes, and with a namespace that namespace's instances likewise. It closes with code 4401 when the session expires."),
        (status = 400, body = String, content_type = "text/plain", description = "Not a websocket handshake, or not a namespace's name."),
        (status = 403, description = "The handshake comes from another origin than the UI's."),
        SignIn,
    )
)]
async fn watch(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<NamespaceQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let session = match require(&app, &headers, "/").await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !same_origin(&app, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let namespace = match q.namespace {
        None => None,
        Some(n) if is_namespace(&n) => Some(n),
        Some(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    ws.on_upgrade(move |socket| stream(app, session, namespace, socket))
}

/// A message of the websocket; its `type` names its kind, so later screens
/// add their own.
#[derive(Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Update<'a> {
    Catalog(CatalogUpdate<'a>),
    Instances(InstancesUpdate<'a>),
}

/// The catalog, on connecting and after it changed.
#[derive(Serialize, ToSchema)]
struct CatalogUpdate<'a> {
    catalog: &'a Catalog,
}

/// The namespace's instances, on connecting and after they changed.
#[derive(Serialize, ToSchema)]
struct InstancesUpdate<'a> {
    instances: &'a Instances,
}

async fn stream(app: Arc<App>, session: Session, namespace: Option<String>, mut socket: WebSocket) {
    let mut changes = app.cache.subscribe();
    let ends = Duration::from_secs(u64::try_from(session.expires - now()).unwrap_or(0));
    let expired = tokio::time::sleep(ends);
    tokio::pin!(expired);
    let mut recheck = tokio::time::interval(RECHECK);
    let mut last: Option<Catalog> = None;
    let mut last_instances: Option<Instances> = None;
    loop {
        let catalog = app.catalog(&session.user).await;
        if last.as_ref() != Some(&catalog) {
            let message = json!(Update::Catalog(CatalogUpdate { catalog: &catalog })).to_string();
            if socket.send(Message::Text(message.into())).await.is_err() {
                return;
            }
            last = Some(catalog);
        }
        if let Some(namespace) = &namespace {
            let instances = app.instances(&session.user, namespace).await;
            if last_instances.as_ref() != Some(&instances) {
                let message = json!(Update::Instances(InstancesUpdate {
                    instances: &instances
                }))
                .to_string();
                if socket.send(Message::Text(message.into())).await.is_err() {
                    return;
                }
                last_instances = Some(instances);
            }
        }
        tokio::select! {
            changed = changes.changed() => {
                if changed.is_err() {
                    return;
                }
                // Gathers a burst of changes into one message.
                tokio::time::sleep(Duration::from_millis(50)).await;
                changes.borrow_and_update();
            }
            _ = recheck.tick() => {
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    return;
                }
            }
            () = &mut expired => {
                let frame = CloseFrame { code: 4401, reason: "the session expired".into() };
                let _ = socket.send(Message::Close(Some(frame))).await;
                return;
            }
            message = socket.recv() => match message {
                None | Some(Err(_) | Ok(Message::Close(_))) => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

/// The built app: its assets for anyone, its pages for people signed in.
async fn files(State(app): Shared, headers: HeaderMap, uri: Uri) -> Response {
    let path = uri.path();
    if path.starts_with("/api/") || path.starts_with("/auth/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    if path == "/index.html" {
        return redirect("/");
    }
    let Some(relative) = safe_path(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let is_file = relative
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'));
    if is_file {
        return serve(&relative, path.starts_with("/assets/"));
    }
    if path != "/signed-out" {
        let return_to = uri.path_and_query().map_or("/", |p| p.as_str());
        if let Err(r) = require(&app, &headers, return_to).await {
            return r;
        }
    }
    serve("index.html", false)
}

/// The built web app, embedded when the binary was built: each file's path
/// in the app, with `/` between its parts, and its bytes, sorted by path.
static WEB: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/web.rs"));

/// A file of the built web app, by its path in the app.
fn web_file(name: &str) -> Option<&'static [u8]> {
    WEB.binary_search_by(|(n, _)| (*n).cmp(name))
        .ok()
        .map(|i| WEB[i].1)
}

/// Whether the binary was built with the web app.
pub fn has_web_app() -> bool {
    web_file("index.html").is_some()
}

/// The request path as a path in the app, or `None` when it would leave it.
fn safe_path(path: &str) -> Option<String> {
    let decoded = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    let mut parts = Vec::new();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

fn serve(name: &str, immutable: bool) -> Response {
    let Some(body) = web_file(name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let cache = if immutable {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [
            (CONTENT_TYPE, HeaderValue::from_static(content_type(name))),
            (CACHE_CONTROL, HeaderValue::from_static(cache)),
        ],
        body,
    )
        .into_response()
}

fn content_type(file: &str) -> &'static str {
    match FsPath::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod api_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_app() {
        assert_eq!(
            safe_path("/assets/app.js").as_deref(),
            Some("assets/app.js")
        );
        assert_eq!(safe_path("/").as_deref(), Some(""));
        assert_eq!(safe_path("/../etc/passwd"), None);
        assert_eq!(safe_path("/assets/%2e%2e/%2e%2e/etc/passwd"), None);
        assert_eq!(safe_path("/assets/./x.js").as_deref(), Some("assets/x.js"));
    }

    #[test]
    fn a_namespace_is_a_dns_label() {
        assert!(is_namespace("shop-prod"));
        for bad in ["", "Shop", "-shop", "shop-", "a.b", "a/b", &"a".repeat(64)] {
            assert!(!is_namespace(bad), "{bad}");
        }
    }

    #[test]
    fn the_web_app_is_sorted_for_lookups() {
        assert!(WEB.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn files_get_their_content_type() {
        assert_eq!(content_type("a/b.woff2"), "font/woff2");
        assert_eq!(content_type("index.html"), "text/html; charset=utf-8");
        assert_eq!(content_type("x"), "application/octet-stream");
    }
}
