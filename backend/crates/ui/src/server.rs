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
//!
//! This file holds the router and what every handler shares. The handlers
//! are in its modules: `auth` (signing in and out), `queries` (answers from
//! the cache, which `views` works out), `edits` and `environments` (changes
//! made as the person), `objects` (reads made as the person), `watch` (the
//! websocket) and `files` (the built web app).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use utoipa::openapi::OpenApi as Document;
use utoipa::{IntoResponses, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::access::{ClusterReviewer, Reviews};
use crate::cache::Cache;
use crate::changes::Refusal;
use crate::config::Config;
use crate::oidc::Provider;
use crate::session::{Sealer, Session};

/// Everything the handlers share; `R` answers the access reviews, the
/// cluster but in tests.
pub struct App<R = ClusterReviewer> {
    pub config: Config,
    pub provider: Arc<Provider>,
    pub sealer: Sealer,
    pub cache: Cache,
    pub reviews: Reviews<R>,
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
    components(schemas(watch::Update))
)]
struct ApiDoc;

/// The routes under `/api/` and `/auth/` with their description: the server
/// and the document both come from here.
fn api() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(auth::login))
        .routes(routes!(auth::callback))
        .routes(routes!(auth::logout))
        .routes(routes!(auth::me))
        .routes(routes!(queries::get_catalog))
        .routes(routes!(
            queries::get_instances,
            edits::create_instance,
            edits::change_instance,
            edits::delete_instance
        ))
        .routes(routes!(queries::get_panel))
        .routes(routes!(queries::get_search))
        .routes(routes!(queries::get_projects))
        .routes(routes!(queries::get_diff))
        .routes(routes!(environments::delete_environment))
        .routes(routes!(environments::save_layout))
        .routes(routes!(objects::reveal))
        .routes(routes!(objects::logs))
        .routes(routes!(objects::get_object))
        .routes(routes!(edits::manifest))
        .routes(routes!(edits::get_form))
        .routes(routes!(watch::watch))
}

/// The server's routes.
pub fn router(app: Arc<App>) -> Router {
    let (api, _) = api().split_for_parts();
    api.route("/healthz", get(|| async { "ok" }))
        .fallback(files::files)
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

/// The session of a request that changes something as the person, which
/// must come from the UI's own pages.
async fn require_change(app: &App, headers: &HeaderMap) -> Result<Session, Response> {
    let session = require(app, headers, "/").await?;
    if !auth::same_origin(app, headers) {
        return Err(refused(
            StatusCode::FORBIDDEN,
            "the request comes from another origin than the UI's",
        ));
    }
    Ok(session)
}

/// A change's body: 415 when it is not sent as JSON, 400 when it is not of
/// its shape.
fn json_body<T>(body: Result<Json<T>, JsonRejection>) -> Result<T, Response> {
    match body {
        Ok(Json(body)) => Ok(body),
        Err(JsonRejection::MissingJsonContentType(e)) => {
            Err(refused(StatusCode::UNSUPPORTED_MEDIA_TYPE, e.body_text()))
        }
        Err(e) => Err(refused(StatusCode::BAD_REQUEST, e.body_text())),
    }
}

/// A refusal of the UI's own, with its message.
fn refused(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(Refusal::plain(message))).into_response()
}

/// The API server's refusal with the fields it names, or 502 when it
/// cannot be reached.
fn refusal(error: kube::Error) -> Response {
    match error {
        kube::Error::Api(status) => (
            StatusCode::from_u16(status.code).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(Refusal::of(&status)),
        )
            .into_response(),
        e => (
            StatusCode::BAD_GATEWAY,
            Json(Refusal::plain(format!("Cannot reach the API server: {e}"))),
        )
            .into_response(),
    }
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

fn text(status: StatusCode, body: impl Into<String>) -> Response {
    (
        status,
        [(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        )],
        body.into(),
    )
        .into_response()
}

mod auth;
mod edits;
mod environments;
mod files;
mod objects;
mod queries;
mod views;
mod watch;

pub use files::has_web_app;
#[cfg(test)]
use views::Part;

#[cfg(test)]
mod api_tests;

#[cfg(test)]
mod watch_tests;

#[cfg(test)]
mod tests {
    use appbahn_api::is_dns_label as is_namespace;

    #[test]
    fn a_namespace_is_a_dns_label() {
        assert!(is_namespace("shop-prod"));
        for bad in ["", "Shop", "-shop", "shop-", "a.b", "a/b", &"a".repeat(64)] {
            assert!(!is_namespace(bad), "{bad}");
        }
    }
}
