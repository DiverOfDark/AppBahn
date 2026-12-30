//! Signing in and out: the session a request carries, the challenge that
//! sends a browser to the identity provider, and the routes under `/auth/`.

use axum::extract::{Query, State};
use axum::http::header::{COOKIE, LOCATION, ORIGIN, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use k8s_openapi::api::authentication::v1::SelfSubjectReview;
use kube::api::PostParams;
use kube::config::AuthInfo;
use kube::{Api, Client};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::access::Reviewer;
use crate::catalog;
use crate::oidc;
use crate::session::{
    LOGIN_COOKIE, Login, SESSION_COOKIE, Session, User, clear_cookie, cookie, login_cookie,
    set_cookie,
};

use super::{App, Shared, SignIn, failed, header, now, redirect, require};

/// Browsers drop cookies larger than this.
const MAX_COOKIE: usize = 4000;

impl<R: Reviewer> App<R> {
    /// The request's session, when it carries a valid one.
    pub(super) fn session(&self, headers: &HeaderMap) -> Option<Session> {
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
    pub(super) fn as_user(&self, id_token: &str) -> Result<Client, String> {
        let mut config = self.kube.clone();
        config.auth_info = AuthInfo {
            token: Some(id_token.to_owned().into()),
            ..AuthInfo::default()
        };
        Client::try_from(config).map_err(|e| format!("cannot reach the API server: {e}"))
    }

    pub(super) fn cookie(&self, name: &str, value: &str, path: &str, max_age: i64) -> HeaderValue {
        header(&set_cookie(
            name,
            value,
            path,
            max_age,
            self.config.secure(),
        ))
    }

    pub(super) fn clear(&self, name: &str, path: &str) -> HeaderValue {
        header(&clear_cookie(name, path, self.config.secure()))
    }

    /// Sends the browser to the provider to sign in, then back to
    /// `return_to`.
    pub(super) async fn challenge(&self, return_to: &str) -> Response {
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
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct LoginQuery {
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
pub(super) async fn login(State(app): Shared, Query(q): Query<LoginQuery>) -> Response {
    app.challenge(q.return_to.as_deref().unwrap_or("/")).await
}

/// What the identity provider sends the browser back with.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct CallbackQuery {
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
pub(super) async fn callback(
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
pub(super) async fn logout(State(app): Shared, headers: HeaderMap) -> Response {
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
pub(super) fn same_origin(app: &App, headers: &HeaderMap) -> bool {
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
    /// Whether they may create templates, and so see the platform's pages.
    platform: bool,
    /// The version of AppBahn the UI is: the commit it was built from, or
    /// its release's version.
    version: &'static str,
}

/// The version this binary was built as: the commit, when the build named
/// one in `APPBAHN_COMMIT`, else the version of its release.
pub(super) const VERSION: &str = built(option_env!("APPBAHN_COMMIT"), env!("CARGO_PKG_VERSION"));

/// `commit` unless the build named none or an empty one, then `release`.
pub(super) const fn built(commit: Option<&'static str>, release: &'static str) -> &'static str {
    match commit {
        Some(commit) if !commit.is_empty() => commit,
        _ => release,
    }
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
pub(super) async fn me(State(app): Shared, headers: HeaderMap) -> Result<Response, Response> {
    let s = require(&app, &headers, "/").await?;
    let platform = app
        .reviews
        .check(&s.user, &catalog::manage_question())
        .await
        .is_ok_and(|answer| answer.allowed);
    Ok(Json(Me {
        name: &s.name,
        username: &s.user.username,
        groups: &s.user.groups,
        platform,
        version: VERSION,
    })
    .into_response())
}
