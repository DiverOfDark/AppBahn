//! The websocket: what a person sees, sent again as it changes.

use std::sync::Arc;
use std::time::Duration;

use appbahn_api::is_dns_label as is_namespace;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

use crate::catalog::Catalog;
use crate::diff::EnvironmentDiff;
use crate::namespace::Instances;
use crate::panel::Panel;
use crate::projects::Projects;
use crate::session::Session;

use super::auth::same_origin;
use super::views::Part;
use super::{App, Shared, SignIn, now, require};

/// How often an open catalog is checked again without a change in the
/// cache, so a new permission shows without a reload; also the websocket's
/// keep-alive.
const RECHECK: Duration = Duration::from_secs(30);

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct WatchQuery {
    /// A namespace's name, whose instances to follow.
    #[serde(default)]
    namespace: Option<String>,
    /// With `namespace` and `name`, the CRD name of an instance's kind,
    /// `<plural>.<group>`, whose resource panel to follow.
    #[serde(default)]
    kind: Option<String>,
    /// With `namespace` and `kind`, the instance's name.
    #[serde(default)]
    name: Option<String>,
    /// With `namespace`, the namespace of the environment whose diff with
    /// it to follow; empty for the next of its project.
    #[serde(default)]
    diff: Option<String>,
}

/// The live catalog, with `?namespace=` that namespace's instances, and
/// with `&kind=` and `&name=` one instance's resource panel, with `&diff=`
/// the namespace's diff with another environment of its project: a message
/// with each on connecting and after every change the person may see.
#[utoipa::path(
    get,
    path = "/api/watch",
    params(WatchQuery),
    responses(
        (status = 101, description = "The websocket. Each text message is an `Update`: the catalog and the projects the person may read on connecting and after they change, with a namespace that namespace's instances likewise, with a kind and a name that instance's resource panel likewise, and with `diff` its diff with that environment likewise. It closes with code 4401 when the session expires."),
        (status = 400, body = String, content_type = "text/plain", description = "Not a websocket handshake, or not a namespace's name."),
        (status = 403, description = "The handshake comes from another origin than the UI's."),
        SignIn,
    )
)]
pub(super) async fn watch(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<WatchQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, Response> {
    let session = require(&app, &headers, "/").await?;
    if !same_origin(&app, &headers) {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    let namespace = match q.namespace {
        None => None,
        Some(n) if is_namespace(&n) => Some(n),
        Some(_) => return Err(StatusCode::BAD_REQUEST.into_response()),
    };
    let instance = match (&namespace, q.kind, q.name) {
        (Some(_), Some(kind), Some(name)) if !kind.is_empty() && !name.is_empty() => {
            Some((kind, name))
        }
        (_, None, None) => None,
        _ => return Err(StatusCode::BAD_REQUEST.into_response()),
    };
    let compare = match (&namespace, q.diff) {
        (_, None) => None,
        (Some(_), Some(d)) if d.is_empty() => Some(None),
        (Some(_), Some(d)) if is_namespace(&d) => Some(Some(d)),
        _ => return Err(StatusCode::BAD_REQUEST.into_response()),
    };
    // Each connection logs under a number of its own and its namespace.
    static CONNECTIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let span = tracing::debug_span!(
        "watch",
        connection = CONNECTIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        namespace = namespace.as_deref().unwrap_or_default(),
    );
    Ok(ws.on_upgrade(move |socket| {
        tracing::Instrument::instrument(
            stream(app, session, namespace, instance, compare, socket),
            span,
        )
    }))
}

/// A message of the websocket; its `type` names its kind, so later screens
/// add their own.
#[derive(Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(super) enum Update<'a> {
    Catalog(CatalogUpdate<'a>),
    Projects(ProjectsUpdate<'a>),
    Instances(InstancesUpdate<'a>),
    Panel(PanelUpdate<'a>),
    Diff(DiffUpdate<'a>),
}

/// The diff of two environments, on connecting and after it changed.
#[derive(Serialize, ToSchema)]
pub(super) struct DiffUpdate<'a> {
    diff: &'a EnvironmentDiff,
}

/// The projects the person may read, on connecting and after they changed.
#[derive(Serialize, ToSchema)]
pub(super) struct ProjectsUpdate<'a> {
    projects: &'a Projects,
}

/// The catalog, on connecting and after it changed.
#[derive(Serialize, ToSchema)]
pub(super) struct CatalogUpdate<'a> {
    catalog: &'a Catalog,
}

/// The namespace's instances, on connecting and after they changed.
#[derive(Serialize, ToSchema)]
pub(super) struct InstancesUpdate<'a> {
    instances: &'a Instances,
    /// Whether these are only the namespace's own instances, sent first on
    /// a connection: the complete list follows, and whoever holds one
    /// already keeps it.
    partial: bool,
}

/// One instance's resource panel, on connecting and after it changed.
#[derive(Serialize, ToSchema)]
pub(super) struct PanelUpdate<'a> {
    /// The namespace of the instance.
    namespace: &'a str,
    /// The CRD name of its kind.
    kind: &'a str,
    /// Its name.
    name: &'a str,
    panel: &'a Panel,
}

async fn stream(
    app: Arc<App>,
    session: Session,
    namespace: Option<String>,
    instance: Option<(String, String)>,
    compare: Option<Option<String>>,
    mut socket: WebSocket,
) {
    let mut changes = app.cache.subscribe();
    let ends = Duration::from_secs(u64::try_from(session.expires - now()).unwrap_or(0));
    let expired = tokio::time::sleep(ends);
    tokio::pin!(expired);
    let mut recheck = tokio::time::interval(RECHECK);
    let mut last: Option<Catalog> = None;
    let mut last_projects: Option<Projects> = None;
    let mut last_instances: Option<Instances> = None;
    let mut last_panel: Option<Panel> = None;
    let mut last_diff: Option<EnvironmentDiff> = None;
    let mut first = true;
    loop {
        use futures::StreamExt;
        let started = tokio::time::Instant::now();
        let mut parts = app.updates(
            &session.user,
            namespace.as_deref(),
            instance.as_ref().map(|(k, n)| (k.as_str(), n.as_str())),
            compare.as_ref().map(Option::as_deref),
            std::mem::take(&mut first),
        );
        while let Some(part) = parts.next().await {
            // Each part is sent once it changed, as soon as it is ready.
            let (kind, message) = match part {
                Part::Catalog(catalog) => {
                    if last.as_ref() == Some(&catalog) {
                        continue;
                    }
                    let message =
                        json!(Update::Catalog(CatalogUpdate { catalog: &catalog })).to_string();
                    last = Some(catalog);
                    ("catalog", message)
                }
                Part::Projects(projects) => {
                    if last_projects.as_ref() == Some(&projects) {
                        continue;
                    }
                    let message = json!(Update::Projects(ProjectsUpdate {
                        projects: &projects
                    }))
                    .to_string();
                    last_projects = Some(projects);
                    ("projects", message)
                }
                Part::OwnInstances(own) => {
                    // Only until the complete list is sent.
                    let Some(instances) = own.filter(|_| last_instances.is_none()) else {
                        continue;
                    };
                    let message = json!(Update::Instances(InstancesUpdate {
                        instances: &instances,
                        partial: true,
                    }))
                    .to_string();
                    last_instances = Some(instances);
                    ("own instances", message)
                }
                Part::Instances(instances) => {
                    if last_instances.as_ref() == Some(&instances) {
                        continue;
                    }
                    let message = json!(Update::Instances(InstancesUpdate {
                        instances: &instances,
                        partial: false,
                    }))
                    .to_string();
                    last_instances = Some(instances);
                    ("instances", message)
                }
                Part::Panel(panel) => {
                    let (Some(namespace), Some((kind, name)), Some(panel)) =
                        (&namespace, &instance, panel)
                    else {
                        continue;
                    };
                    if last_panel.as_ref() == Some(&panel) {
                        continue;
                    }
                    let message = json!(Update::Panel(PanelUpdate {
                        namespace,
                        kind,
                        name,
                        panel: &panel,
                    }))
                    .to_string();
                    last_panel = Some(panel);
                    ("panel", message)
                }
                Part::Diff(diff) => {
                    let Some(diff) = diff else {
                        continue;
                    };
                    if last_diff.as_ref() == Some(&diff) {
                        continue;
                    }
                    let message = json!(Update::Diff(DiffUpdate { diff: &diff })).to_string();
                    last_diff = Some(diff);
                    ("diff", message)
                }
            };
            tracing::debug!(
                kind,
                after = ?started.elapsed(),
                user = %session.user.username,
                "a websocket message is ready",
            );
            if socket.send(Message::Text(message.into())).await.is_err() {
                return;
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
