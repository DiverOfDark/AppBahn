//! The routes that answer from the cache: what [`super::views`] works out,
//! as JSON.

use appbahn_api::is_dns_label as is_namespace;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::catalog::Catalog;
use crate::diff::EnvironmentDiff;
use crate::namespace::Instances;
use crate::panel::Panel;
use crate::projects::Projects;
use crate::search::Search;

use super::{Shared, SignIn, require, text};

/// The catalog as the person may see it.
#[utoipa::path(
    get,
    path = "/api/catalog",
    responses(
        (status = 200, body = Catalog, description = "The catalog as the person may see it."),
        SignIn,
    )
)]
pub(super) async fn get_catalog(
    State(app): Shared,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let s = require(&app, &headers, "/").await?;
    Ok(Json(app.catalog(&s.user).await).into_response())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct NamespaceQuery {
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
pub(super) async fn get_instances(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<NamespaceQuery>,
) -> Result<Response, Response> {
    let session = require(&app, &headers, "/").await?;
    Ok(match q.namespace.filter(|n| is_namespace(n)) {
        Some(namespace) => Json(app.instances(&session.user, &namespace).await).into_response(),
        None => text(
            StatusCode::BAD_REQUEST,
            "name a namespace: ?namespace=<name>",
        ),
    })
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct PanelQuery {
    /// The instance's namespace.
    namespace: String,
    /// The CRD name of its kind, `<plural>.<group>`.
    kind: String,
    /// The instance's name.
    name: String,
}

/// One instance's resource panel as the person may see it: its tree of
/// objects and its events.
#[utoipa::path(
    get,
    path = "/api/panel",
    params(PanelQuery),
    responses(
        (status = 200, body = Panel, description = "The instance's tree and events as the person may see them."),
        (status = 400, body = String, content_type = "text/plain", description = "A parameter is missing, or names no namespace."),
        (status = 404, body = String, content_type = "text/plain", description = "No such instance that the person may see."),
        SignIn,
    )
)]
pub(super) async fn get_panel(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<PanelQuery>,
) -> Result<Response, Response> {
    let session = require(&app, &headers, "/").await?;
    if !is_namespace(&q.namespace) || q.kind.is_empty() || q.name.is_empty() {
        return Err(text(
            StatusCode::BAD_REQUEST,
            "name a namespace, a kind and an instance",
        ));
    }
    Ok(
        match app
            .panel(&session.user, &q.namespace, &q.kind, &q.name)
            .await
        {
            Some(panel) => Json(panel).into_response(),
            None => text(
                StatusCode::NOT_FOUND,
                format!(
                    "there is no {} named {} in {} that you may see",
                    q.kind, q.name, q.namespace
                ),
            ),
        },
    )
}

/// What the command palette may find for the person.
#[utoipa::path(
    get,
    path = "/api/search",
    responses(
        (status = 200, body = Search, description = "The templates and the instances the person may see, from the shared cache."),
        SignIn,
    )
)]
pub(super) async fn get_search(
    State(app): Shared,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let s = require(&app, &headers, "/").await?;
    Ok(Json(app.search(&s.user).await).into_response())
}

/// The projects the person may read, with their environments.
#[utoipa::path(
    get,
    path = "/api/projects",
    responses(
        (status = 200, body = Projects, description = "The projects the person may read, from the shared cache: every one when they may list projects, else each they may get."),
        SignIn,
    )
)]
pub(super) async fn get_projects(
    State(app): Shared,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let s = require(&app, &headers, "/").await?;
    Ok(Json(app.projects(&s.user).await).into_response())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct DiffQuery {
    /// The namespace of the environment to compare.
    namespace: String,
    /// The namespace of the environment to compare it with; without it,
    /// the next of the project's environments, or the one before the last.
    #[serde(default)]
    with: Option<String>,
}

/// How two environments of a project differ, as the person may see them.
#[utoipa::path(
    get,
    path = "/api/diff",
    params(DiffQuery),
    responses(
        (status = 200, body = EnvironmentDiff, description = "How the two environments differ, from the shared cache, as the person may see them."),
        (status = 400, body = String, content_type = "text/plain", description = "Not a namespace's name."),
        (status = 404, body = String, content_type = "text/plain", description = "No project the person may read has both namespaces as environments."),
        SignIn,
    )
)]
pub(super) async fn get_diff(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<DiffQuery>,
) -> Result<Response, Response> {
    let session = require(&app, &headers, "/").await?;
    if !is_namespace(&q.namespace) || q.with.as_deref().is_some_and(|w| !is_namespace(w)) {
        return Err(text(
            StatusCode::BAD_REQUEST,
            "name two namespaces: ?namespace=<name>&with=<name>",
        ));
    }
    Ok(
        match app
            .diff(&session.user, &q.namespace, q.with.as_deref())
            .await
        {
            Some(d) => Json(d).into_response(),
            None => text(
                StatusCode::NOT_FOUND,
                format!(
                    "no project you may read has {} and another environment to compare it with",
                    q.namespace
                ),
            ),
        },
    )
}
