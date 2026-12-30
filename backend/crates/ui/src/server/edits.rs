//! The routes that create, change and delete an instance, with the form
//! they are filled in from and the template's manifest.

use std::time::Duration;

use appbahn_api::{CrdIdentity, ResourceTemplate, is_dns_label as is_namespace};
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use k8s_openapi::api::core::v1::{ConfigMap, Secret};
use k8s_openapi::api::storage::v1::StorageClass;
use kube::api::{DeleteParams, DynamicObject, Patch, PatchParams, PostParams};
use kube::{Api, ResourceExt};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::access::Action;
use crate::catalog;
use crate::changes::{
    self, Changed, Choices, Editing, Form, InstanceChange, NewInstance, Pick, Refusal,
};
use crate::instances;
use crate::session::Session;

use super::{
    App, Shared, SignIn, api_error, json_body, refusal, refused, require, require_change, text,
};

impl App {
    /// The instances in `namespace` of the kinds `templates` generate, as
    /// far as the person may list each kind: what a picker of the
    /// resources a slot or a reference takes offers.
    async fn offer(
        &self,
        session: &Session,
        namespace: &str,
        templates: Vec<&ResourceTemplate>,
    ) -> changes::Offer {
        let mut offer = changes::Offer::default();
        for template in templates {
            let crd = template.spec.crd.crd_name();
            offer.kinds.push(template.spec.crd.kind.clone());
            let question = instances::question(&crd, namespace);
            if !self.allowed(&session.user, &question).await {
                offer.denied.push(question.permission());
                continue;
            }
            offer.instances.extend(
                self.cache
                    .instances(&crd)
                    .iter()
                    .filter(|i| i.namespace().as_deref() == Some(namespace))
                    .map(|i| changes::Offered {
                        name: i.name_any(),
                        kind: template.spec.crd.kind.clone(),
                    }),
            );
        }
        offer.kinds.sort();
        offer.kinds.dedup();
        offer.instances.sort();
        offer.instances.dedup();
        offer.denied.sort();
        offer.denied.dedup();
        offer
    }

    /// The names a `clusterPicker` of `kind` offers the person in
    /// `namespace`: the instances of a generated kind from the shared cache,
    /// and the names of StorageClasses, Secrets and ConfigMaps listed as
    /// the person, metadata only, so no Secret's value reaches the UI.
    /// `None` for a kind it does not know.
    pub(super) async fn choices(
        &self,
        session: &Session,
        kind: &str,
        namespace: &str,
    ) -> Option<Choices> {
        use crate::instances::Related;
        let pick = Pick::of(kind, &self.cache.crds_of(kind))?;
        let question = pick.question(namespace);
        if !self.allowed(&session.user, &question).await {
            return Some(Choices {
                names: Vec::new(),
                denied: Some(question.permission()),
            });
        }
        let listed = |names: Result<Vec<String>, kube::Error>| match names {
            Ok(mut names) => {
                names.sort();
                Choices {
                    names,
                    denied: None,
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, user = %session.user.username, "cannot list a picker's names");
                Choices {
                    names: Vec::new(),
                    denied: Some(question.permission()),
                }
            }
        };
        let params = kube::api::ListParams::default();
        let client = match self.as_user(&session.id_token) {
            Ok(c) => c,
            Err(_) => return Some(listed(Ok(Vec::new()))),
        };
        Some(match pick {
            Pick::Instances(crd) => listed(Ok(self
                .cache
                .instances(&crd)
                .iter()
                .filter(|i| i.namespace().as_deref() == Some(namespace))
                .map(|i| i.name_any())
                .collect())),
            Pick::StorageClass => listed(
                Api::<StorageClass>::all(client)
                    .list_metadata(&params)
                    .await
                    .map(|l| l.items.iter().map(ResourceExt::name_any).collect()),
            ),
            Pick::Secret => listed(
                Api::<Secret>::namespaced(client, namespace)
                    .list_metadata(&params)
                    .await
                    .map(|l| l.items.iter().map(ResourceExt::name_any).collect()),
            ),
            Pick::ConfigMap => listed(
                Api::<ConfigMap>::namespaced(client, namespace)
                    .list_metadata(&params)
                    .await
                    .map(|l| l.items.iter().map(ResourceExt::name_any).collect()),
            ),
        })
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
pub(super) async fn manifest(
    State(app): Shared,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Response, Response> {
    let session = require(&app, &headers, "/").await?;
    let client = app
        .as_user(&session.id_token)
        .map_err(|e| text(StatusCode::BAD_GATEWAY, e))?;
    let mut template = Api::<ResourceTemplate>::all(client)
        .get(&name)
        .await
        .map_err(api_error)?;
    template.metadata.managed_fields = None;
    Ok(match serde_saphyr::to_string(&template) {
        Ok(yaml) => text(StatusCode::OK, yaml),
        Err(e) => text(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    })
}

/// A template's form: its parameter schema and UI hints, read from the
/// shared cache, and whether the person may create an instance of its kind
/// in the namespace.
#[utoipa::path(
    get,
    path = "/api/templates/{name}/form",
    params(("name" = String, Path, description = "The template's name."), FormQuery),
    responses(
        (status = 200, body = Form, description = "The template's form, for a new instance in the namespace, or for the one it edits."),
        (status = 400, body = String, content_type = "text/plain", description = "No namespace, or not a namespace's name."),
        (status = 403, body = String, content_type = "text/plain", description = "The person may not list templates; names the permission."),
        (status = 404, body = String, content_type = "text/plain", description = "No accepted template of that name, or no instance of its kind of that name that the person may read."),
        SignIn,
    )
)]
pub(super) async fn get_form(
    State(app): Shared,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<FormQuery>,
) -> Result<Response, Response> {
    let session = require(&app, &headers, "/").await?;
    let Some(namespace) = q.namespace.filter(|n| is_namespace(n)) else {
        return Err(text(
            StatusCode::BAD_REQUEST,
            "name a namespace: ?namespace=<name>",
        ));
    };
    let _ = tokio::time::timeout(Duration::from_secs(10), app.cache.ready()).await;
    let list = catalog::question();
    if !app.allowed(&session.user, &list).await {
        return Err(text(
            StatusCode::FORBIDDEN,
            format!("Seeing templates takes {}", list.permission()),
        ));
    }
    let Some(template) = app
        .cache
        .templates()
        .into_iter()
        .find(|t| t.name_any() == name && crate::cache::accepted(t))
    else {
        return Err(text(
            StatusCode::NOT_FOUND,
            format!("there is no accepted template named {name:?}"),
        ));
    };
    let question = changes::create_question(&template.spec.crd, &namespace);
    let create = Action {
        allowed: app.allowed(&session.user, &question).await,
        permission: question.permission(),
    };
    let mut form = changes::form(&template, &namespace, create);
    if let Some(editing) = &q.instance {
        let crd = template.spec.crd.crd_name();
        let readable = app
            .allowed(&session.user, &instances::question(&crd, &namespace))
            .await;
        let found = app.cache.instances(&crd).into_iter().find(|i| {
            i.namespace().as_deref() == Some(namespace.as_str()) && i.name_any() == *editing
        });
        let (true, Some(found)) = (readable, found) else {
            return Err(text(
                StatusCode::NOT_FOUND,
                format!(
                    "there is no {} named {editing:?} in {namespace} that you may read",
                    template.spec.crd.kind
                ),
            ));
        };
        let question = changes::question("patch", &crd, &namespace);
        form.instance = Some(Editing {
            name: editing.clone(),
            resource_version: found.resource_version().unwrap_or_default(),
            generation: found.metadata.generation.unwrap_or_default(),
            spec: found.data["spec"].clone(),
            update: Action {
                allowed: app.allowed(&session.user, &question).await,
                permission: question.permission(),
            },
        });
    }
    for (param, widget) in template.spec.ui.iter().flat_map(|ui| &ui.widgets) {
        if widget.type_ != appbahn_api::WidgetType::ClusterPicker {
            continue;
        }
        let Some(kind) = &widget.kind else { continue };
        let choices = app
            .choices(&session, kind, &namespace)
            .await
            .unwrap_or_default();
        form.choices.insert(param.clone(), choices);
    }
    let templates = app.cache.templates();
    for contract in changes::contracts(&template) {
        let offer = app
            .offer(
                &session,
                &namespace,
                changes::providers(
                    templates
                        .iter()
                        .map(AsRef::as_ref)
                        .filter(|t| crate::cache::accepted(t)),
                    &contract,
                ),
            )
            .await;
        form.offers.insert(contract, offer);
    }
    Ok(Json(form).into_response())
}

/// Which template's form, for an instance in which namespace.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct FormQuery {
    /// The namespace's name.
    #[serde(default)]
    namespace: Option<String>,
    /// The instance to edit, by name; none for a new one.
    #[serde(default)]
    instance: Option<String>,
}

/// Changes an instance's parameters as the person, with their own token:
/// one JSON merge patch of its spec, naming the `resourceVersion` the
/// change was made against, as `kubectl patch --type merge` sends it.
#[utoipa::path(
    patch,
    path = "/api/instances",
    request_body(content = InstanceChange, description = "The change."),
    responses(
        (status = 200, body = Changed, description = "Changed."),
        (status = 400, body = Refusal, description = "Not a change, not one of a kind a template generates, or its namespace is not a namespace's name."),
        (status = 403, body = Refusal, description = "The request comes from another origin than the UI's, or the API server's refusal: the person may not change it. Any other error status of the API server comes the same way, with the fields it names."),
        (status = 404, body = Refusal, description = "The API server's refusal: no such instance."),
        (status = 409, body = Refusal, description = "The API server's refusal: the instance changed since the change was made."),
        (status = 415, body = Refusal, description = "The body is not `application/json`."),
        (status = 422, body = Refusal, description = "The API server's refusal: the change is invalid; names each field it refuses."),
        (status = 502, body = Refusal, description = "The API server cannot be reached."),
        SignIn,
    )
)]
pub(super) async fn change_instance(
    State(app): Shared,
    headers: HeaderMap,
    body: Result<Json<InstanceChange>, JsonRejection>,
) -> Result<Response, Response> {
    let session = require_change(&app, &headers).await?;
    let change = json_body(body)?;
    let namespace = change.metadata.namespace.clone();
    let templates = app.cache.templates();
    let crd = generated_kind(&templates, &change.api_version, &change.kind, &namespace)?;
    let client = app
        .as_user(&session.id_token)
        .map_err(|e| refused(StatusCode::BAD_GATEWAY, e))?;
    let params = PatchParams {
        field_manager: Some(changes::FIELD_MANAGER.to_owned()),
        ..PatchParams::default()
    };
    let name = change.metadata.name.clone();
    let api = Api::<DynamicObject>::namespaced_with(client, &namespace, &crd.api_resource());
    // The change is refused once the instance's spec moved on since the
    // form opened: its generation differs. Its status and metadata move its
    // resourceVersion alone, so the patch names the version just read; when
    // such a write lands between the read and the patch, the instance is
    // read and checked again.
    let mut reads = 0;
    let patched = loop {
        reads += 1;
        let current = api.get(&name).await.map_err(refusal)?;
        if current.metadata.generation != Some(change.metadata.generation) {
            return Err((StatusCode::CONFLICT, Json(Refusal::changed(&name))).into_response());
        }
        let version = current.metadata.resource_version.unwrap_or_default();
        match api
            .patch(
                &name,
                &params,
                &Patch::Merge(changes::patch(&change, &version)),
            )
            .await
        {
            Err(kube::Error::Api(s)) if s.code == 409 && reads < 3 => continue,
            done => break done,
        }
    };
    let changed = patched.map_err(refusal)?;
    tracing::info!(user = %session.user.username, %namespace, %name, kind = %crd.kind, "changed an instance");
    Ok(Json(Changed {
        namespace,
        crd: crd.crd_name(),
        name,
        generation: changed.metadata.generation,
    })
    .into_response())
}

/// Which instance to delete.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct InstanceQuery {
    /// Its namespace.
    namespace: String,
    /// Its kind's CRD name, `<plural>.<group>`.
    crd: String,
    /// Its name.
    name: String,
}

/// Deletes an instance as the person, with their own token, as
/// `kubectl delete` does.
#[utoipa::path(
    delete,
    path = "/api/instances",
    params(InstanceQuery),
    responses(
        (status = 200, body = Changed, description = "Deleting: the API server accepted the delete; the instance goes once its finalizers let it."),
        (status = 400, body = Refusal, description = "A parameter is missing, names no namespace, or no kind a template generates."),
        (status = 403, body = Refusal, description = "The request comes from another origin than the UI's, or the API server's refusal: the person may not delete it. Any other error status of the API server comes the same way."),
        (status = 404, body = Refusal, description = "The API server's refusal: no such instance."),
        (status = 502, body = Refusal, description = "The API server cannot be reached."),
        SignIn,
    )
)]
pub(super) async fn delete_instance(
    State(app): Shared,
    headers: HeaderMap,
    query: Result<Query<InstanceQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Response> {
    let session = require_change(&app, &headers).await?;
    let Ok(Query(q)) = query else {
        return Err(refused(
            StatusCode::BAD_REQUEST,
            "name the instance: ?namespace=&crd=&name=",
        ));
    };
    let templates = app.cache.templates();
    let Some(crd) = templates
        .iter()
        .map(|t| &t.spec.crd)
        .find(|c| c.crd_name() == q.crd)
    else {
        return Err(refused(
            StatusCode::BAD_REQUEST,
            format!("{} is not a kind a template generates", q.crd),
        ));
    };
    if !is_namespace(&q.namespace) || q.name.is_empty() {
        return Err(refused(
            StatusCode::BAD_REQUEST,
            "name a namespace and an instance",
        ));
    }
    let client = app
        .as_user(&session.id_token)
        .map_err(|e| refused(StatusCode::BAD_GATEWAY, e))?;
    Api::<DynamicObject>::namespaced_with(client, &q.namespace, &crd.api_resource())
        .delete(&q.name, &DeleteParams::default())
        .await
        .map_err(refusal)?;
    tracing::info!(user = %session.user.username, namespace = %q.namespace, name = %q.name, kind = %crd.kind, "deleted an instance");
    Ok(Json(Changed {
        namespace: q.namespace,
        crd: q.crd,
        name: q.name,
        generation: None,
    })
    .into_response())
}

/// Creates an instance as the person, with their own token: the object
/// the form built, as `kubectl create -f` would send it. Only instances of
/// the kinds templates generate are created.
#[utoipa::path(
    post,
    path = "/api/instances",
    request_body(content = NewInstance, description = "The instance, as `kubectl create -f` would send it."),
    responses(
        (status = 201, body = Changed, description = "Created."),
        (status = 400, body = Refusal, description = "Not an instance, not one of a kind a template generates, or its namespace is not a namespace's name."),
        (status = 403, body = Refusal, description = "The request comes from another origin than the UI's, or the API server's refusal: the person may not create it. Any other error status of the API server comes the same way, with the fields it names."),
        (status = 409, body = Refusal, description = "The API server's refusal: an instance of that name exists; names `metadata.name`."),
        (status = 415, body = Refusal, description = "The body is not `application/json`."),
        (status = 422, body = Refusal, description = "The API server's refusal: the instance is invalid; names each field it refuses."),
        (status = 502, body = Refusal, description = "The API server cannot be reached."),
        SignIn,
    )
)]
pub(super) async fn create_instance(
    State(app): Shared,
    headers: HeaderMap,
    body: Result<Json<NewInstance>, JsonRejection>,
) -> Result<Response, Response> {
    let session = require_change(&app, &headers).await?;
    let new = json_body(body)?;
    let namespace = new.metadata.namespace.clone();
    let templates = app.cache.templates();
    let crd = generated_kind(&templates, &new.api_version, &new.kind, &namespace)?;
    let instance: DynamicObject = serde_json::to_value(&new)
        .and_then(serde_json::from_value)
        .map_err(|e| refused(StatusCode::BAD_REQUEST, e.to_string()))?;
    let client = app
        .as_user(&session.id_token)
        .map_err(|e| refused(StatusCode::BAD_GATEWAY, e))?;
    let params = PostParams {
        field_manager: Some(changes::FIELD_MANAGER.to_owned()),
        ..PostParams::default()
    };
    let created = Api::<DynamicObject>::namespaced_with(client, &namespace, &crd.api_resource())
        .create(&params, &instance)
        .await
        .map_err(refusal)?;
    tracing::info!(user = %session.user.username, %namespace, name = %created.name_any(), kind = %crd.kind, "created an instance");
    Ok((
        StatusCode::CREATED,
        Json(Changed {
            namespace,
            crd: crd.crd_name(),
            name: created.name_any(),
            generation: created.metadata.generation,
        }),
    )
        .into_response())
}

/// The generated kind an instance sent by `apiVersion` and `kind` is of,
/// or 400 when no template generates it or `namespace` names no namespace.
fn generated_kind<'a>(
    templates: &'a [std::sync::Arc<ResourceTemplate>],
    api_version: &str,
    kind: &str,
    namespace: &str,
) -> Result<&'a CrdIdentity, Response> {
    let Some(crd) = changes::kind_of(api_version, kind, templates.iter().map(AsRef::as_ref)) else {
        return Err(refused(
            StatusCode::BAD_REQUEST,
            format!("{api_version} {kind} is not a kind a template generates"),
        ));
    };
    if !is_namespace(namespace) {
        return Err(refused(
            StatusCode::BAD_REQUEST,
            format!("{namespace:?} is not a namespace's name"),
        ));
    }
    Ok(crd)
}
