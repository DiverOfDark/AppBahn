//! The routes that read from the API server as the person: a secret
//! output's value, a pod's log lines and an object's manifest.

use std::time::Duration;

use appbahn_api::is_dns_label as is_namespace;
use axum::extract::{Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use k8s_openapi::api::core::v1::{Pod, Secret};
use kube::Api;
use kube::api::{DynamicObject, LogParams};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::object::{self, ObjectManifest};

use super::{Shared, SignIn, api_error, now, require, text};

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct SecretQuery {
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
pub(super) async fn reveal(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<SecretQuery>,
) -> Result<Response, Response> {
    let session = require(&app, &headers, "/").await?;
    if !is_namespace(&q.namespace) || q.name.is_empty() || q.name.contains('/') {
        return Err(text(
            StatusCode::BAD_REQUEST,
            "name a namespace, a Secret and a key",
        ));
    }
    let client = app
        .as_user(&session.id_token)
        .map_err(|e| text(StatusCode::BAD_GATEWAY, e))?;
    let secret = Api::<Secret>::namespaced(client, &q.namespace)
        .get(&q.name)
        .await
        .map_err(api_error)?;
    let Some(value) = secret.data.unwrap_or_default().remove(&q.key) else {
        return Err(text(
            StatusCode::NOT_FOUND,
            format!("the Secret {} has no key {:?}", q.name, q.key),
        ));
    };
    let mut response = text(
        StatusCode::OK,
        String::from_utf8_lossy(&value.0).into_owned(),
    );
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// How many of a container's last lines a read of its logs starts with.
const TAIL_LINES: i64 = 1000;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct LogsQuery {
    /// The pod's namespace.
    namespace: String,
    /// The pod's name.
    pod: String,
    /// The container's name; the pod's only container without one.
    #[serde(default)]
    container: Option<String>,
    /// Whether to go on with each line the container writes, until either
    /// end closes the stream.
    #[serde(default)]
    follow: bool,
}

/// A container's logs, read from the API server with the person's own
/// token, so their RBAC decides: its last thousand lines and, following,
/// each new one, streamed as the API server sends them; never cached,
/// never logged.
#[utoipa::path(
    get,
    path = "/api/logs",
    params(LogsQuery),
    responses(
        (status = 200, body = String, content_type = "text/plain", description = "The lines, streamed; with `follow`, until either end closes the stream.", headers(("Cache-Control" = String, description = "`no-store`."))),
        (status = 400, body = String, content_type = "text/plain", description = "A parameter is missing, or names no namespace or pod; or the API server's message, such as for a pod of several containers and no container named."),
        (status = 403, body = String, content_type = "text/plain", description = "The API server's message: the person may not read the pod's logs. Any other error status of the API server comes the same way."),
        (status = 404, body = String, content_type = "text/plain", description = "The API server's message: no such pod or container."),
        (status = 502, body = String, content_type = "text/plain", description = "The API server cannot be reached."),
        SignIn,
    )
)]
pub(super) async fn logs(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<LogsQuery>,
) -> Result<Response, Response> {
    let session = require(&app, &headers, "/").await?;
    let name_ok = |n: &str| !n.is_empty() && !n.contains('/');
    if !is_namespace(&q.namespace)
        || !name_ok(&q.pod)
        || q.container.as_deref().is_some_and(|c| !name_ok(c))
    {
        return Err(text(StatusCode::BAD_REQUEST, "name a namespace and a pod"));
    }
    let client = app
        .as_user(&session.id_token)
        .map_err(|e| text(StatusCode::BAD_GATEWAY, e))?;
    let params = LogParams {
        container: q.container,
        follow: q.follow,
        tail_lines: Some(TAIL_LINES),
        ..LogParams::default()
    };
    let reader = Api::<Pod>::namespaced(client, &q.namespace)
        .log_stream(&q.pod, &params)
        .await
        .map_err(api_error)?;
    let chunks = futures::stream::unfold(Box::pin(reader), |mut reader| async move {
        use futures::AsyncReadExt;
        let mut buffer = vec![0; 8192];
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => None,
            Ok(n) => {
                buffer.truncate(n);
                Some((
                    Ok::<_, std::io::Error>(axum::body::Bytes::from(buffer)),
                    reader,
                ))
            }
        }
    });
    // The stream ends with the session, whose ID token read it.
    let ends = Duration::from_secs(u64::try_from(session.expires - now()).unwrap_or(0));
    let chunks = futures::StreamExt::take_until(chunks, tokio::time::sleep(ends));
    Ok((
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            ),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        axum::body::Body::from_stream(chunks),
    )
        .into_response())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct ObjectQuery {
    /// The object's namespace.
    namespace: String,
    /// Its API group; empty, or left out, for the core group.
    #[serde(default)]
    group: String,
    /// Its kind, such as `Deployment`.
    kind: String,
    /// Its name.
    name: String,
}

/// One object as the API server holds it now, read with the person's own
/// token, so their RBAC decides: its live manifest, a Secret's values
/// masked, and, for an object AppBahn applied, the fields it applied;
/// never cached, never logged.
#[utoipa::path(
    get,
    path = "/api/object",
    params(ObjectQuery),
    responses(
        (status = 200, body = ObjectManifest, description = "The object as the API server holds it now.", headers(("Cache-Control" = String, description = "`no-store`."))),
        (status = 400, body = String, content_type = "text/plain", description = "A parameter is missing, or names no namespace."),
        (status = 403, body = String, content_type = "text/plain", description = "The API server's message: the person may not read the object. Any other error status of the API server comes the same way."),
        (status = 404, body = String, content_type = "text/plain", description = "The API server serves no such kind, or holds no such object."),
        (status = 502, body = String, content_type = "text/plain", description = "The API server cannot be reached."),
        SignIn,
    )
)]
pub(super) async fn get_object(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<ObjectQuery>,
) -> Result<Response, Response> {
    let session = require(&app, &headers, "/").await?;
    let name_ok = |n: &str| !n.is_empty() && !n.contains('/');
    if !is_namespace(&q.namespace)
        || !name_ok(&q.kind)
        || !name_ok(&q.name)
        || q.group.contains('/')
    {
        return Err(text(
            StatusCode::BAD_REQUEST,
            "name a namespace, a kind and an object",
        ));
    }
    let client = app
        .as_user(&session.id_token)
        .map_err(|e| text(StatusCode::BAD_GATEWAY, e))?;
    let served = match kube::discovery::oneshot::group(&client, &q.group).await {
        Ok(group) => group.recommended_kind(&q.kind),
        Err(kube::Error::Discovery(_)) => None,
        Err(e) => return Err(api_error(e)),
    };
    let Some((resource, _)) = served else {
        let group = if q.group.is_empty() {
            "the core group"
        } else {
            &q.group
        };
        return Err(text(
            StatusCode::NOT_FOUND,
            format!("the API server serves no kind {} in {group}", q.kind),
        ));
    };
    let object = Api::<DynamicObject>::namespaced_with(client, &q.namespace, &resource)
        .get(&q.name)
        .await
        .map_err(api_error)?;
    let value = serde_json::to_value(&object).unwrap_or_default();
    let mut response = Json(object::manifest(value)).into_response();
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}
