//! The routes that change a project's namespaces: deleting an orphaned
//! environment and saving a canvas layout.

use appbahn_api::is_dns_label as is_namespace;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use k8s_openapi::api::core::v1::{ConfigMap, Namespace};
use kube::Api;
use kube::api::{DeleteParams, Patch, PatchParams, PostParams};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

use crate::changes::Refusal;
use crate::layout;
use crate::projects;

use super::{Shared, SignIn, json_body, refusal, refused, require_change};

/// Which orphaned environment to delete.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct EnvironmentQuery {
    /// Its namespace.
    namespace: String,
}

/// An orphaned environment whose namespace is being deleted.
#[derive(Serialize, ToSchema)]
struct DeletedEnvironment {
    /// The project it was an environment of.
    project: String,
    /// The environment it was.
    environment: String,
    namespace: String,
}

/// Deletes the namespace of an orphaned environment as the person, with
/// their own token, as `kubectl delete namespace` does. Only a namespace
/// that a project the person may read lists as orphaned.
#[utoipa::path(
    delete,
    path = "/api/environments",
    params(EnvironmentQuery),
    responses(
        (status = 200, body = DeletedEnvironment, description = "Deleting: the API server accepted the delete; the namespace goes once what is in it is gone."),
        (status = 400, body = Refusal, description = "No namespace named, or not a namespace's name."),
        (status = 403, body = Refusal, description = "The request comes from another origin than the UI's, or the API server's refusal: the person may not delete the namespace. Any other error status of the API server comes the same way."),
        (status = 404, body = Refusal, description = "No project the person may read lists the namespace as orphaned, or the API server's refusal: no such namespace."),
        (status = 502, body = Refusal, description = "The API server cannot be reached."),
        SignIn,
    )
)]
pub(super) async fn delete_environment(
    State(app): Shared,
    headers: HeaderMap,
    query: Result<Query<EnvironmentQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Response> {
    let session = require_change(&app, &headers).await?;
    let Ok(Query(q)) = query else {
        return Err(refused(
            StatusCode::BAD_REQUEST,
            "name the namespace: ?namespace=",
        ));
    };
    if !is_namespace(&q.namespace) {
        return Err(refused(
            StatusCode::BAD_REQUEST,
            format!("{} is not a namespace's name", q.namespace),
        ));
    }
    let seen = app.projects(&session.user).await;
    let Some((project, environment)) = projects::orphan(&seen, &q.namespace) else {
        return Err(refused(
            StatusCode::NOT_FOUND,
            format!(
                "{} is not the namespace of an orphaned environment of a project you may read",
                q.namespace
            ),
        ));
    };
    let deleted = DeletedEnvironment {
        project: project.name.clone(),
        environment: environment.name.clone(),
        namespace: q.namespace,
    };
    let client = app
        .as_user(&session.id_token)
        .map_err(|e| refused(StatusCode::BAD_GATEWAY, e))?;
    Api::<Namespace>::all(client)
        .delete(&deleted.namespace, &DeleteParams::default())
        .await
        .map_err(refusal)?;
    tracing::info!(user = %session.user.username, namespace = %deleted.namespace, project = %deleted.project, "deleted an orphaned environment's namespace");
    Ok(Json(deleted).into_response())
}

/// Saves where the person placed nodes of a namespace's canvas, as them,
/// with their own token: a merge patch of the ConfigMap
/// `appbahn-canvas-layout` that sets the position of each node moved and
/// drops those of nodes gone, or, when there is none yet, its creation.
/// Only nodes on the person's canvas are saved.
#[utoipa::path(
    put,
    path = "/api/layout",
    request_body = layout::MovedNodes,
    responses(
        (status = 204, description = "Saved."),
        (status = 400, body = Refusal, description = "Not a namespace's name, or a node not on the person's canvas of it."),
        (status = 403, body = Refusal, description = "The request comes from another origin than the UI's, or the API server's refusal: the person may not write the ConfigMap. Any other error status of the API server comes the same way."),
        (status = 415, body = Refusal, description = "The body is not sent as JSON."),
        (status = 502, body = Refusal, description = "The API server cannot be reached."),
        SignIn,
    )
)]
pub(super) async fn save_layout(
    State(app): Shared,
    headers: HeaderMap,
    body: Result<Json<layout::MovedNodes>, JsonRejection>,
) -> Result<Response, Response> {
    let session = require_change(&app, &headers).await?;
    let moved = json_body(body)?;
    if !is_namespace(&moved.namespace) {
        return Err(refused(
            StatusCode::BAD_REQUEST,
            format!("{} is not a namespace's name", moved.namespace),
        ));
    }
    let canvas = app.instances(&session.user, &moved.namespace).await.canvas;
    if let Some(id) = moved
        .positions
        .keys()
        .find(|id| !canvas.nodes.iter().any(|n| &n.id == *id))
    {
        return Err(refused(
            StatusCode::BAD_REQUEST,
            format!("{id} is not a node of your canvas of {}", moved.namespace),
        ));
    }
    let client = app
        .as_user(&session.id_token)
        .map_err(|e| refused(StatusCode::BAD_GATEWAY, e))?;
    let api = Api::<ConfigMap>::namespaced(client, &moved.namespace);
    let live = app.live_nodes(&moved.namespace);
    let patch =
        |map: Option<&ConfigMap>| json!({"data": layout::data(map, &moved.positions, &live)});
    let saved = app.cache.layout(&moved.namespace);
    let update = |map: Option<&ConfigMap>| {
        let body = patch(map);
        let api = api.clone();
        async move {
            api.patch(layout::NAME, &PatchParams::default(), &Patch::Merge(body))
                .await
                .map(|_| ())
        }
    };
    let create = || {
        let map = ConfigMap {
            metadata: kube::api::ObjectMeta {
                name: Some(layout::NAME.to_owned()),
                labels: Some(
                    [(appbahn_api::MANAGED_BY.to_owned(), "appbahn-ui".to_owned())].into(),
                ),
                ..kube::api::ObjectMeta::default()
            },
            data: Some(
                moved
                    .positions
                    .iter()
                    .map(|(id, p)| (layout::key(id), layout::value(*p)))
                    .collect(),
            ),
            ..ConfigMap::default()
        };
        let api = api.clone();
        async move { api.create(&PostParams::default(), &map).await.map(|_| ()) }
    };
    let code =
        |w: &Result<(), kube::Error>, c: u16| matches!(w, Err(kube::Error::Api(s)) if s.code == c);
    // The first write is the one the person was asked about, from what the
    // cache holds: a patch of the ConfigMap there is, or the creation of
    // one, since a person who may only create it is refused any patch
    // before the API server looks whether it exists. Each falls back to
    // the other when the cache is behind: someone else created it meanwhile
    // (the creation conflicts), or deleted it (the patch finds none).
    let mut creating = saved.is_none();
    let mut written = if creating {
        create().await
    } else {
        update(saved.as_deref()).await
    };
    if !creating && code(&written, 404) {
        creating = true;
        written = create().await;
    }
    if creating && code(&written, 409) {
        written = update(None).await;
    }
    written.map_err(refusal)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
