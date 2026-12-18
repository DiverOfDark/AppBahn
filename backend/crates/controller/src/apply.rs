//! Applying rendered objects: server-side apply under AppBahn's one field
//! manager, into the instance's namespace, owned by the instance so garbage
//! collection removes them with it.
//!
//! Each object is annotated with the manifest it was rendered from, and the
//! key of its item for a manifest with `forEach`; a binding Secret with the
//! contract it was written for. An object the instance no
//! longer renders is deleted, but only when it is the instance's, applied
//! by AppBahn for that manifest.
//!
//! An apply sets every field the template sets and takes back any edit to
//! them; fields the template does not set are left alone. Yielded fields
//! are set when the object is created and never taken back: the fields a
//! manifest lists under `yields:`, the restart annotation of a workload's
//! pod template, and `replicas` of a workload an autoscaler scales.
//!
//! An object that does not exist is created, which fails when another
//! writer created it first; one that does exist is applied with its UID, so
//! the API server refuses the write when the object was replaced since its
//! owner was checked. Either way an object another owner holds is never
//! written. An apply that keeps yielded fields carries the resource version
//! they were read at, so it never takes back a write made in between.

use std::collections::HashMap;
use std::sync::Mutex;

use appbahn_api::{
    FIELD_MANAGER, KEY_ANNOTATION, MANAGED_BY, MANAGER, MANIFEST_ANNOTATION, RenderedObject,
};
use appbahn_template::{FieldPath, Rendered, objects};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{FieldsV1, ManagedFieldsEntry};
use kube::api::{
    ApiResource, DeleteParams, DynamicObject, GroupVersionKind, ListParams, Patch, PatchParams,
    PostParams, Preconditions,
};
use kube::discovery::Scope;
use kube::{Api, Client, ResourceExt};
use serde_json::{Map, Value, json};

/// The annotation `kubectl rollout restart` sets on a pod template.
pub const RESTARTED_AT: &str = "kubectl.kubernetes.io/restartedAt";

/// Why an object was not applied, as the instance's status says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// An object of that name exists and is not the instance's.
    Conflict(String),
    /// The rendered object cannot be applied as it is.
    Invalid(String),
    /// The API server refused it.
    Refused(String),
}

/// Applies objects, knowing the kinds the API server serves.
pub struct Applier {
    client: Client,
    kinds: Mutex<HashMap<String, (ApiResource, Scope)>>,
}

/// The applies of one reconcile of one instance.
pub struct Session<'a> {
    applier: &'a Applier,
    namespace: String,
    owner: Value,
    template: String,
    /// The workloads autoscalers in the namespace scale, as `(kind, name)`,
    /// read once per reconcile when needed.
    autoscaled: Option<Vec<(String, String)>>,
}

impl Applier {
    pub fn new(client: Client) -> Applier {
        Applier {
            client,
            kinds: Mutex::new(HashMap::new()),
        }
    }

    /// A session applying into `namespace`, every object owned by `owner`,
    /// an owner reference, and labelled with the template's name.
    pub fn session(&self, namespace: &str, owner: Value, template: &str) -> Session<'_> {
        Session {
            applier: self,
            namespace: namespace.to_owned(),
            owner,
            template: template.to_owned(),
            autoscaled: None,
        }
    }

    /// The resource and scope of a kind, or `None` when the API server does
    /// not serve it.
    pub(crate) async fn resolve(
        &self,
        gvk: &GroupVersionKind,
    ) -> Result<Option<(ApiResource, Scope)>, kube::Error> {
        let key = format!("{}/{}/{}", gvk.group, gvk.version, gvk.kind);
        if let Some(found) = self.kinds.lock().expect("the kinds lock").get(&key) {
            return Ok(Some(found.clone()));
        }
        match kube::discovery::pinned_kind(&self.client, gvk).await {
            Ok((resource, caps)) => {
                let found = (resource, caps.scope);
                self.kinds
                    .lock()
                    .expect("the kinds lock")
                    .insert(key, found.clone());
                Ok(Some(found))
            }
            Err(kube::Error::Discovery(_)) => Ok(None),
            Err(kube::Error::Api(s)) if s.code == 404 => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// An object that may be written: into the instance's namespace, and
/// absent or the instance's own when it was read.
pub struct Checked {
    api: Api<DynamicObject>,
    object: Value,
    yields: Vec<FieldPath>,
    group: String,
    kind: String,
    name: String,
    what: String,
    live: Option<DynamicObject>,
    secret: bool,
}

impl Session<'_> {
    /// Applies one rendered object and returns it as the API server now
    /// has it; a refusal is the template's or the cluster's to fix, any
    /// other error is retried.
    pub async fn apply(
        &mut self,
        rendered: &Rendered,
    ) -> Result<Result<Value, Refusal>, kube::Error> {
        match self.check(rendered).await? {
            Ok(checked) => self.write(checked).await,
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    /// Checks that a rendered object may be written, without writing it:
    /// its kind is served and namespaced, and the object is absent or the
    /// instance's own.
    pub async fn check(
        &mut self,
        rendered: &Rendered,
    ) -> Result<Result<Checked, Refusal>, kube::Error> {
        self.check_object(
            &rendered.object,
            &rendered.yields,
            &objects::annotations(rendered),
            rendered.secret,
        )
        .await
    }

    /// Applies an instance's binding Secret for `contract`, such as
    /// `postgresql/v1`, and returns it as the API server now has it. A
    /// change to its outputs updates it in place.
    pub async fn apply_binding(
        &mut self,
        secret: &Value,
        contract: &str,
    ) -> Result<Result<Value, Refusal>, kube::Error> {
        match self
            .check_object(secret, &[], &objects::binding_annotations(contract), true)
            .await?
        {
            Ok(checked) => self.write(checked).await,
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    /// Checks an object with these annotations set, or removed where
    /// `None`, that takes back no field of `yields` from an existing one.
    /// The API server's messages about a `secret` object are not shown.
    async fn check_object(
        &mut self,
        object: &Value,
        yields: &[FieldPath],
        set: &[(&str, Option<String>)],
        secret: bool,
    ) -> Result<Result<Checked, Refusal>, kube::Error> {
        let api_version = object["apiVersion"].as_str().unwrap_or_default().to_owned();
        let kind = object["kind"].as_str().unwrap_or_default().to_owned();
        let name = object["metadata"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let what = format!("{kind} {name}");
        let gvk = gvk(&api_version, &kind);
        let Some((resource, scope)) = self.applier.resolve(&gvk).await? else {
            return Ok(Err(Refusal::Refused(format!(
                "the API server does not serve the kind {kind} of {api_version}"
            ))));
        };
        if scope != Scope::Namespaced {
            return Ok(Err(Refusal::Invalid(format!(
                "{what} is cluster-scoped; a template renders namespaced objects, into its instance's namespace"
            ))));
        }
        let object =
            match objects::prepare(object, &self.namespace, &self.owner, &self.template, set) {
                Ok(object) => object,
                Err(why) => return Ok(Err(Refusal::Invalid(why))),
            };

        let api = Api::<DynamicObject>::namespaced_with(
            self.applier.client.clone(),
            &self.namespace,
            &resource,
        );
        let live = match api.get_opt(&name).await {
            Ok(live) => live,
            Err(kube::Error::Api(s)) if is_refusal(s.code) => {
                return Ok(Err(Refusal::Refused(format!(
                    "cannot read {what}: {}",
                    s.message
                ))));
            }
            Err(e) => return Err(e),
        };
        if let Some(refusal) = live.as_ref().and_then(|l| self.not_ours(&what, l)) {
            return Ok(Err(refusal));
        }
        Ok(Ok(Checked {
            api,
            object,
            yields: yields.to_vec(),
            group: gvk.group.clone(),
            kind,
            name,
            what,
            live,
            secret,
        }))
    }

    /// Writes a checked object and returns it as the API server now has
    /// it. One that was absent is created, which fails when another writer
    /// created it first; one that was there is applied with its UID, so the
    /// API server refuses the write when it was replaced since.
    pub async fn write(&mut self, checked: Checked) -> Result<Result<Value, Refusal>, kube::Error> {
        let Checked {
            api,
            mut object,
            yields,
            group,
            kind,
            name,
            what,
            live,
            secret,
        } = checked;
        let live = match live {
            Some(live) => live,
            None => match api
                .create(
                    &PostParams {
                        field_manager: Some(FIELD_MANAGER.to_owned()),
                        ..PostParams::default()
                    },
                    &serde_json::from_value(object.clone()).map_err(kube::Error::SerdeError)?,
                )
                .await
            {
                Ok(created) => created,
                // Created by another writer since it was read: check whose.
                Err(kube::Error::Api(s)) if s.code == 409 => match api.get_opt(&name).await? {
                    Some(live) => live,
                    None => return Err(kube::Error::Api(s)),
                },
                Err(kube::Error::Api(s)) if is_refusal(s.code) => {
                    return Ok(Err(refused(&what, &s, secret)));
                }
                Err(e) => return Err(e),
            },
        };
        if let Some(refusal) = self.not_ours(&what, &live) {
            return Ok(Err(refusal));
        }
        let live = if needs_reset(&live) {
            reset_managed_fields(&api, &name, live).await?
        } else {
            live
        };
        object["metadata"]["uid"] = json!(live.metadata.uid);
        let version = live.metadata.resource_version.clone();
        let live = serde_json::to_value(live).unwrap_or_default();
        let kept = self.yields(&yields, &group, &kind, &name).await?;
        if !kept.is_empty() {
            // The yielded values are the ones just read: a write since then,
            // such as an autoscaler's, makes the API server refuse the apply,
            // and the next reconcile reads it again, instead of the apply
            // taking it back.
            object["metadata"]["resourceVersion"] = json!(version);
        }
        for path in kept {
            match path.get(&live) {
                Some(value) => path.set(&mut object, value.clone()),
                None => {
                    path.remove(&mut object);
                }
            }
        }

        let params = PatchParams::apply(FIELD_MANAGER).force();
        match api.patch(&name, &params, &Patch::Apply(&object)).await {
            Ok(applied) => Ok(Ok(serde_json::to_value(applied).unwrap_or_default())),
            Err(kube::Error::Api(s)) if is_refusal(s.code) => Ok(Err(refused(&what, &s, secret))),
            Err(e) => Err(e),
        }
    }

    /// The conflict to report when the instance is not the controller of
    /// `live`, naming the one that is.
    fn not_ours(&self, what: &str, live: &DynamicObject) -> Option<Refusal> {
        let uid = self.owner["uid"].as_str().unwrap_or_default();
        let controller = live
            .metadata
            .owner_references
            .iter()
            .flatten()
            .find(|o| o.controller == Some(true));
        match controller {
            Some(o) if o.uid == uid => None,
            Some(o) => Some(Refusal::Conflict(format!(
                "{what} already exists and is managed by {} {}",
                o.kind, o.name
            ))),
            None => Some(Refusal::Conflict(format!(
                "{what} already exists and is not managed by this instance"
            ))),
        }
    }
    /// Settles an object the instance rendered before but did not apply in
    /// this reconcile, and returns whether its status should still list
    /// it. One that is gone, or is not the instance's object applied by
    /// AppBahn for that manifest, is dropped from the list and never
    /// touched; one that is `stale`, rendered no more, is deleted.
    pub async fn settle(
        &mut self,
        entry: &RenderedObject,
        stale: bool,
    ) -> Result<bool, kube::Error> {
        let what = format!("{} {}", entry.kind, entry.name);
        let gvk = gvk(&entry.api_version, &entry.kind);
        let Some((resource, _)) = self.applier.resolve(&gvk).await? else {
            tracing::warn!(object = %what, api_version = %entry.api_version, "cannot settle an object of a kind the API server does not serve");
            return Ok(true);
        };
        let api = Api::<DynamicObject>::namespaced_with(
            self.applier.client.clone(),
            &self.namespace,
            &resource,
        );
        let live = match api.get_opt(&entry.name).await {
            Ok(Some(live)) => live,
            Ok(None) => return Ok(false),
            Err(kube::Error::Api(s)) if is_refusal(s.code) => {
                tracing::warn!(object = %what, message = %s.message, "cannot read an object to settle");
                return Ok(true);
            }
            Err(e) => return Err(e),
        };
        let uid = self.owner["uid"].as_str().unwrap_or_default();
        let owned = controlled_by(&live, uid);
        let managed = live.labels().get(MANAGED_BY).is_some_and(|v| v == MANAGER);
        let annotation = |k: &str| live.annotations().get(k).cloned();
        let same_manifest = annotation(MANIFEST_ANNOTATION).as_ref() == Some(&entry.manifest)
            && annotation(KEY_ANNOTATION) == entry.key;
        if !(owned && managed && same_manifest) {
            return Ok(false);
        }
        if !stale {
            return Ok(true);
        }
        let params = DeleteParams {
            preconditions: Some(Preconditions {
                uid: live.metadata.uid.clone(),
                resource_version: None,
            }),
            ..DeleteParams::background()
        };
        match api.delete(&entry.name, &params).await {
            Ok(_) => {
                tracing::info!(object = %what, manifest = %entry.manifest, key = ?entry.key, "deleted an object the instance renders no more");
                Ok(false)
            }
            Err(kube::Error::Api(s)) if s.code == 404 => Ok(false),
            // Replaced by another object of that name meanwhile.
            Err(kube::Error::Api(s)) if s.code == 409 => Ok(true),
            Err(kube::Error::Api(s)) if is_refusal(s.code) => {
                tracing::warn!(object = %what, message = %s.message, "cannot delete an object the instance renders no more");
                Ok(true)
            }
            Err(e) => Err(e),
        }
    }

    /// The fields of an existing object that are never taken back.
    async fn yields(
        &mut self,
        listed: &[FieldPath],
        group: &str,
        kind: &str,
        name: &str,
    ) -> Result<Vec<FieldPath>, kube::Error> {
        let mut paths = listed.to_vec();
        if group == "apps" && ["Deployment", "StatefulSet", "DaemonSet"].contains(&kind) {
            paths.push(FieldPath::of(&[
                "spec",
                "template",
                "metadata",
                "annotations",
                RESTARTED_AT,
            ]));
        }
        if group == "apps"
            && ["Deployment", "StatefulSet", "ReplicaSet"].contains(&kind)
            && self
                .autoscaled()
                .await?
                .iter()
                .any(|(k, n)| k == kind && n == name)
        {
            paths.push(FieldPath::of(&["spec", "replicas"]));
        }
        Ok(paths)
    }

    /// The workloads autoscalers in the namespace scale.
    async fn autoscaled(&mut self) -> Result<&[(String, String)], kube::Error> {
        if self.autoscaled.is_none() {
            let api = Api::<HorizontalPodAutoscaler>::namespaced(
                self.applier.client.clone(),
                &self.namespace,
            );
            let found = match api.list(&ListParams::default()).await {
                Ok(list) => list
                    .items
                    .into_iter()
                    .map(|h| (h.spec.scale_target_ref.kind, h.spec.scale_target_ref.name))
                    .collect(),
                Err(kube::Error::Api(s)) if is_refusal(s.code) => {
                    tracing::warn!(namespace = %self.namespace, message = %s.message, "cannot list autoscalers");
                    Vec::new()
                }
                Err(e) => return Err(e),
            };
            self.autoscaled = Some(found);
        }
        Ok(self.autoscaled.as_deref().unwrap_or_default())
    }
}

/// Whether the object's controller is the object with the uid `uid`.
pub(crate) fn controlled_by(object: &impl kube::Resource, uid: &str) -> bool {
    object
        .meta()
        .owner_references
        .iter()
        .flatten()
        .any(|o| o.controller == Some(true) && o.uid == uid)
}

/// The group, version and kind of an `apiVersion` and `kind`.
pub(crate) fn gvk(api_version: &str, kind: &str) -> GroupVersionKind {
    let (group, version) = api_version.split_once('/').unwrap_or(("", api_version));
    GroupVersionKind::gvk(group, version, kind)
}

/// Records the fields AppBahn's create set as applied. A create records its
/// fields under an update, not an apply, and an apply never takes back what
/// an update set; nor what an object with no record at all had when first
/// applied, which the API server gives to `before-first-apply`. Recorded as
/// AppBahn's apply, a field the template stops setting, such as a list
/// item, is removed by the next apply.
///
/// Earlier versions cleared that record instead, so an object they created
/// has its fields as of then under `before-first-apply` as well. The fields
/// AppBahn applies are taken from it, and its others, such as defaults and
/// what other writers set, stay: a field the template stops setting is
/// removed, such as the rolling update of a Deployment that turns to
/// `Recreate`, which the API server refuses alongside it.
///
/// The object's own controllers may write to it between the read and the
/// reset, such as the revision a Deployment gets right after its create;
/// the reset then reads it again and retries, as long as it is the same
/// object.
async fn reset_managed_fields(
    api: &Api<DynamicObject>,
    name: &str,
    mut live: DynamicObject,
) -> Result<DynamicObject, kube::Error> {
    let uid = live.metadata.uid.clone();
    let mut tries = 0;
    loop {
        let reset = json!({"metadata": {
            "managedFields": as_applied(&live),
            "resourceVersion": live.metadata.resource_version,
        }});
        match api
            .patch(name, &PatchParams::default(), &Patch::Merge(&reset))
            .await
        {
            Err(kube::Error::Api(s)) if s.code == 409 && tries < 5 => {
                tries += 1;
                live = match api.get_opt(name).await? {
                    Some(again) if again.metadata.uid == uid => again,
                    _ => return Err(kube::Error::Api(s)),
                };
                if !needs_reset(&live) {
                    return Ok(live);
                }
            }
            result => return result,
        }
    }
}

/// The manager the API server records the fields of an object under when
/// it is first applied with no record of its managers.
const BEFORE_FIRST_APPLY: &str = "before-first-apply";

/// The managed fields of `object` with AppBahn's updates turned into its
/// apply, or dropped when it has applied already, and the fields of its
/// apply taken from `before-first-apply`, which is dropped once it has none
/// left.
fn as_applied(object: &DynamicObject) -> Vec<ManagedFieldsEntry> {
    let ours = |m: &ManagedFieldsEntry, operation: &str| {
        m.manager.as_deref() == Some(FIELD_MANAGER) && m.operation.as_deref() == Some(operation)
    };
    let entries = object.metadata.managed_fields.clone().unwrap_or_default();
    let applied = entries.iter().any(|m| ours(m, "Apply"));
    let entries: Vec<ManagedFieldsEntry> = entries
        .into_iter()
        .filter_map(|mut m| {
            if ours(&m, "Update") && m.subresource.is_none() {
                if applied {
                    return None;
                }
                m.operation = Some("Apply".to_owned());
            }
            Some(m)
        })
        .collect();
    let fields = |m: &ManagedFieldsEntry| match m.fields_v1.as_ref().map(|f| &f.0) {
        Some(Value::Object(set)) => set.clone(),
        _ => Map::new(),
    };
    let mine: Vec<_> = entries
        .iter()
        .filter(|m| ours(m, "Apply") && m.subresource.is_none())
        .map(|m| (m.api_version.clone(), fields(m)))
        .collect();
    entries
        .iter()
        .filter_map(|m| {
            if m.manager.as_deref() != Some(BEFORE_FIRST_APPLY) || m.subresource.is_some() {
                return Some(m.clone());
            }
            let before = fields(m);
            let left = mine
                .iter()
                .filter(|(version, _)| *version == m.api_version)
                .fold(before.clone(), |left, (_, set)| without(&left, set));
            if left == before {
                Some(m.clone())
            } else if left.is_empty() {
                None
            } else {
                Some(ManagedFieldsEntry {
                    fields_v1: Some(FieldsV1(Value::Object(left))),
                    ..m.clone()
                })
            }
        })
        .collect()
}

/// The fields of the set `a` that are not in `b`, both as the API server
/// records them: a tree whose keys name a field or a list item, in which a
/// node that is empty, or has the key `.`, is itself in the set.
fn without(a: &Map<String, Value>, b: &Map<String, Value>) -> Map<String, Value> {
    let member = |node: &Map<String, Value>| node.is_empty() || node.contains_key(".");
    let empty = Map::new();
    let mut left = Map::new();
    for (key, node) in a.iter().filter(|(key, _)| *key != ".") {
        let node = node.as_object().unwrap_or(&empty);
        let Some(other) = b.get(key).map(|o| o.as_object().unwrap_or(&empty)) else {
            left.insert(key.clone(), Value::Object(node.clone()));
            continue;
        };
        let mut kept = without(node, other);
        let itself = member(node) && !member(other);
        if itself && !kept.is_empty() {
            kept.insert(".".to_owned(), json!({}));
        }
        if itself || !kept.is_empty() {
            left.insert(key.clone(), Value::Object(kept));
        }
    }
    left
}

/// Whether the record of the fields of `object` needs to be reset: AppBahn
/// created it and has not applied it since, so its fields are recorded as
/// an update by AppBahn's field manager, or `before-first-apply` holds
/// fields AppBahn applies.
fn needs_reset(object: &DynamicObject) -> bool {
    object
        .metadata
        .managed_fields
        .as_ref()
        .is_some_and(|m| *m != as_applied(object))
}

/// The refusal of a write the API server rejected. Its message may quote
/// the values it rejects, so for an object that holds secret values only
/// its reason is shown.
fn refused(what: &str, status: &kube::core::Status, secret: bool) -> Refusal {
    Refusal::Refused(if secret {
        format!(
            "the API server refused {what} ({}); its message is not shown because {what} holds secret values",
            status.reason
        )
    } else {
        format!("the API server refused {what}: {}", status.message)
    })
}

/// Whether an API status code is a refusal to report rather than a failure
/// to retry.
fn is_refusal(code: u16) -> bool {
    (400..500).contains(&code) && code != 409 && code != 429
}

#[cfg(test)]
pub(crate) mod tests {
    use std::convert::Infallible;
    use std::sync::{Arc, Mutex};

    use bytes::Bytes;
    use http::{Request, Response};
    use http_body_util::{BodyExt, Full};

    use super::*;

    /// A request the fake API server got: method, path, body.
    pub(crate) type Seen = Arc<Mutex<Vec<(String, String, Value)>>>;

    pub(crate) const OWNER: &str = "instance-1";

    pub(crate) fn config_map(owner: &str, managed_by: &str, operation: &str) -> Value {
        json!({
            "apiVersion": "v1", "kind": "ConfigMap",
            "metadata": {
                "name": "shop", "namespace": "prod", "uid": "object-1", "resourceVersion": "7",
                "ownerReferences": [{
                    "apiVersion": "templates.example.com/v1", "kind": "Web", "name": "x",
                    "uid": owner, "controller": true,
                }],
                "managedFields": [{"manager": managed_by, "operation": operation}],
            },
            "data": {"a": "b"},
        })
    }

    pub(crate) fn status(code: u16, reason: &str) -> (u16, Value) {
        (
            code,
            json!({"kind": "Status", "apiVersion": "v1", "status": "Failure",
                   "message": reason, "reason": reason, "code": code}),
        )
    }

    /// An API server serving ConfigMaps, answering each other request with
    /// `answer(method, path, nth request of that method)`.
    pub(crate) fn server(answer: fn(&str, usize) -> (u16, Value)) -> (Client, Seen) {
        let seen: Seen = Arc::default();
        let log = seen.clone();
        let service = tower::service_fn(move |request: Request<kube::client::Body>| {
            let log = log.clone();
            async move {
                let method = request.method().to_string();
                let path = request.uri().path().to_owned();
                let bytes = request
                    .into_body()
                    .collect()
                    .await
                    .map(|b| b.to_bytes())
                    .unwrap_or_default();
                let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                let (code, reply) = if path == "/api/v1" {
                    (
                        200,
                        json!({"kind": "APIResourceList", "groupVersion": "v1", "resources": [{
                            "name": "configmaps", "singularName": "configmap", "namespaced": true,
                            "kind": "ConfigMap", "verbs": ["get", "create", "patch"],
                        }]}),
                    )
                } else {
                    let mut log = log.lock().expect("the log");
                    let nth = log.iter().filter(|(m, ..)| *m == method).count();
                    log.push((method.clone(), path, body));
                    answer(&method, nth)
                };
                let response = Response::builder()
                    .status(code)
                    .header("content-type", "application/json")
                    .body(Full::new(Bytes::from(reply.to_string())))
                    .expect("a response");
                Ok::<_, Infallible>(response)
            }
        });
        (Client::new(service, "default"), seen)
    }

    async fn apply(client: Client) -> Result<Result<Value, Refusal>, kube::Error> {
        let applier = Applier::new(client);
        let owner = json!({
            "apiVersion": "templates.example.com/v1", "kind": "Web", "name": "x",
            "uid": OWNER, "controller": true,
        });
        let mut session = applier.session("prod", owner, "web");
        session
            .apply(&Rendered {
                id: "config".into(),
                key: None,
                secret: false,
                object: json!({"apiVersion": "v1", "kind": "ConfigMap",
                               "metadata": {"name": "shop"}, "data": {"a": "b"}}),
                yields: Vec::new(),
            })
            .await
    }

    pub(crate) fn methods(seen: &Seen) -> Vec<String> {
        seen.lock()
            .expect("the log")
            .iter()
            .map(|(m, ..)| m.clone())
            .collect()
    }

    #[tokio::test]
    async fn an_object_another_writer_created_first_is_a_conflict() {
        let (client, seen) = server(|method, nth| match (method, nth) {
            ("GET", 0) => status(404, "NotFound"),
            ("POST", _) => status(409, "AlreadyExists"),
            ("GET", _) => (200, config_map("instance-2", FIELD_MANAGER, "Apply")),
            _ => status(500, "unexpected"),
        });
        let result = apply(client).await.expect("an answer");
        assert!(
            matches!(&result, Err(Refusal::Conflict(m)) if m.contains("already exists")),
            "{result:?}"
        );
        assert_eq!(methods(&seen), ["GET", "POST", "GET"]);
    }

    #[tokio::test]
    async fn a_new_object_is_created_then_applied_as_the_only_manager() {
        let (client, seen) = server(|method, nth| match (method, nth) {
            ("GET", 0) => status(404, "NotFound"),
            ("POST", _) => (201, config_map(OWNER, FIELD_MANAGER, "Update")),
            ("PATCH", 0) => (200, config_map(OWNER, "other", "Update")),
            ("PATCH", 1) => (200, config_map(OWNER, FIELD_MANAGER, "Apply")),
            _ => status(500, "unexpected"),
        });
        let result = apply(client).await.expect("an answer");
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(methods(&seen), ["GET", "POST", "PATCH", "PATCH"]);
        let seen = seen.lock().expect("the log");
        assert_eq!(seen[1].2["metadata"]["ownerReferences"][0]["uid"], OWNER);
        assert_eq!(
            seen[2].2["metadata"],
            json!({"managedFields": [{"manager": FIELD_MANAGER, "operation": "Apply"}], "resourceVersion": "7"})
        );
        assert_eq!(seen[3].2["metadata"]["uid"], "object-1");
    }

    #[test]
    fn a_create_s_fields_become_appbahn_s_apply_and_others_stay() {
        let object = |entries: Value| -> DynamicObject {
            serde_json::from_value(json!({
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "shop", "managedFields": entries},
            }))
            .expect("an object")
        };
        let status = json!({"manager": "k3s", "operation": "Update", "subresource": "status"});
        let created = object(json!([
            {"manager": FIELD_MANAGER, "operation": "Update", "fieldsType": "FieldsV1",
             "fieldsV1": {"f:data": {}}},
            status,
        ]));
        assert_eq!(
            serde_json::to_value(as_applied(&created)).expect("JSON"),
            json!([
                {"manager": FIELD_MANAGER, "operation": "Apply", "fieldsType": "FieldsV1",
                 "fieldsV1": {"f:data": {}}},
                status,
            ])
        );
        let both = object(json!([
            {"manager": FIELD_MANAGER, "operation": "Update"},
            {"manager": FIELD_MANAGER, "operation": "Apply"},
        ]));
        assert_eq!(
            serde_json::to_value(as_applied(&both)).expect("JSON"),
            json!([{"manager": FIELD_MANAGER, "operation": "Apply"}])
        );
    }

    #[test]
    fn fields_appbahn_applies_are_taken_from_before_first_apply() {
        let object = |entries: Value| -> DynamicObject {
            serde_json::from_value(json!({
                "apiVersion": "apps/v1", "kind": "Deployment",
                "metadata": {"name": "shop", "managedFields": entries},
            }))
            .expect("an object")
        };
        let entry = |manager: &str, operation: &str, fields: Value| {
            json!({"manager": manager, "operation": operation, "apiVersion": "apps/v1",
                   "fieldsType": "FieldsV1", "fieldsV1": fields})
        };
        let ours = entry(
            FIELD_MANAGER,
            "Apply",
            json!({"f:spec": {
                "f:replicas": {},
                "f:strategy": {"f:rollingUpdate": {".": {}, "f:maxSurge": {}}, "f:type": {}},
                "f:template": {"f:spec": {"f:containers": {
                    "k:{\"name\":\"app\"}": {".": {}, "f:name": {}},
                }}},
            }}),
        );
        let legacy = object(json!([
            entry(
                BEFORE_FIRST_APPLY,
                "Update",
                json!({"f:spec": {
                    "f:replicas": {},
                    "f:revisionHistoryLimit": {},
                    "f:strategy": {"f:rollingUpdate": {".": {}, "f:maxSurge": {}}, "f:type": {}},
                    "f:template": {"f:spec": {"f:containers": {
                        "k:{\"name\":\"app\"}": {".": {}, "f:name": {}, "f:terminationMessagePath": {}},
                    }}},
                }}),
            ),
            ours.clone(),
        ]));
        assert!(needs_reset(&legacy));
        assert_eq!(
            serde_json::to_value(as_applied(&legacy)).expect("JSON"),
            json!([
                entry(
                    BEFORE_FIRST_APPLY,
                    "Update",
                    json!({"f:spec": {
                        "f:revisionHistoryLimit": {},
                        "f:template": {"f:spec": {"f:containers": {
                            "k:{\"name\":\"app\"}": {"f:terminationMessagePath": {}},
                        }}},
                    }}),
                ),
                ours.clone(),
            ])
        );

        let covered = object(json!([
            entry(
                BEFORE_FIRST_APPLY,
                "Update",
                json!({"f:spec": {"f:replicas": {}}})
            ),
            ours.clone(),
        ]));
        assert_eq!(
            serde_json::to_value(as_applied(&covered)).expect("JSON"),
            json!([ours])
        );

        let migrated = object(serde_json::to_value(as_applied(&legacy)).expect("JSON"));
        assert!(!needs_reset(&migrated));
    }

    #[tokio::test]
    async fn a_reset_that_loses_a_race_reads_the_object_again_and_retries() {
        let (client, seen) = server(|method, nth| match (method, nth) {
            ("GET", 0) => status(404, "NotFound"),
            ("POST", _) => (201, config_map(OWNER, FIELD_MANAGER, "Update")),
            ("PATCH", 0) => status(409, "Conflict"),
            ("GET", _) => {
                let mut again = config_map(OWNER, FIELD_MANAGER, "Update");
                again["metadata"]["resourceVersion"] = json!("8");
                (200, again)
            }
            ("PATCH", 1) => (200, config_map(OWNER, "other", "Update")),
            ("PATCH", 2) => (200, config_map(OWNER, FIELD_MANAGER, "Apply")),
            _ => status(500, "unexpected"),
        });
        let result = apply(client).await.expect("an answer");
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(
            methods(&seen),
            ["GET", "POST", "PATCH", "GET", "PATCH", "PATCH"]
        );
        assert_eq!(
            seen.lock().expect("the log")[4].2["metadata"]["resourceVersion"],
            "8"
        );
    }

    #[tokio::test]
    async fn an_existing_object_is_applied_with_the_uid_whose_owner_was_checked() {
        let (client, seen) = server(|method, _| match method {
            "GET" => (200, config_map(OWNER, FIELD_MANAGER, "Apply")),
            "PATCH" => (200, config_map(OWNER, FIELD_MANAGER, "Apply")),
            _ => status(500, "unexpected"),
        });
        let result = apply(client).await.expect("an answer");
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(methods(&seen), ["GET", "PATCH"]);
        assert_eq!(
            seen.lock().expect("the log")[1].2["metadata"]["uid"],
            "object-1"
        );
    }

    #[tokio::test]
    async fn an_apply_keeping_yielded_fields_carries_the_version_they_were_read_at() {
        let (client, seen) = server(|method, _| match method {
            "GET" | "PATCH" => (200, config_map(OWNER, FIELD_MANAGER, "Apply")),
            _ => status(500, "unexpected"),
        });
        let applier = Applier::new(client);
        let owner = json!({
            "apiVersion": "templates.example.com/v1", "kind": "Web", "name": "x",
            "uid": OWNER, "controller": true,
        });
        let result = applier
            .session("prod", owner, "web")
            .apply(&Rendered {
                id: "config".into(),
                key: None,
                secret: false,
                object: json!({"apiVersion": "v1", "kind": "ConfigMap",
                               "metadata": {"name": "shop"}, "data": {"a": "rendered"}}),
                yields: vec![FieldPath::of(&["data", "a"])],
            })
            .await
            .expect("an answer");
        assert!(result.is_ok(), "{result:?}");
        let seen = seen.lock().expect("the log");
        assert_eq!(seen[1].2["metadata"]["resourceVersion"], "7");
        assert_eq!(
            seen[1].2["data"]["a"], "b",
            "the yielded value is the live one"
        );
    }

    #[tokio::test]
    async fn an_apply_without_yielded_fields_is_not_tied_to_a_version() {
        let (client, seen) = server(|method, _| match method {
            "GET" | "PATCH" => (200, config_map(OWNER, FIELD_MANAGER, "Apply")),
            _ => status(500, "unexpected"),
        });
        apply(client).await.expect("an answer").expect("applied");
        assert!(
            seen.lock().expect("the log")[1].2["metadata"]
                .get("resourceVersion")
                .is_none()
        );
    }

    #[tokio::test]
    async fn an_object_of_another_owner_is_never_written() {
        let (client, seen) = server(|method, _| match method {
            "GET" => (200, config_map("instance-2", FIELD_MANAGER, "Apply")),
            _ => status(500, "unexpected"),
        });
        let result = apply(client).await.expect("an answer");
        assert!(matches!(result, Err(Refusal::Conflict(_))), "{result:?}");
        assert_eq!(methods(&seen), ["GET"]);
    }

    #[test]
    fn a_refusal_of_an_object_holding_secrets_shows_only_its_reason() {
        let status: kube::core::Status = serde_json::from_value(json!({
            "status": "Failure", "reason": "Invalid", "code": 422,
            "message": "Database.db.example.com \"d\" is invalid: spec.auth.password: Unsupported value: \"hunter2\"",
        }))
        .expect("a status");
        let Refusal::Refused(shown) = refused("Database d", &status, true) else {
            panic!("a refusal")
        };
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.contains("Invalid"), "{shown}");
        let Refusal::Refused(shown) = refused("Database d", &status, false) else {
            panic!("a refusal")
        };
        assert!(shown.contains("Unsupported value"), "{shown}");
    }
}
