//! Sharing a resource with other namespaces.
//!
//! A slot may `ref` a resource of another namespace when a
//! `ResourceGrant` there matches the instance's namespace, by name or by
//! its labels, and the resource's template has a tenancy for the slot's
//! contract. The instance then gets its own tenant of the resource: a
//! `ResourceClaim` in the resource's namespace, which the controller
//! creates, owned by the resource, and deletes when the instance no longer
//! fills its slot so or is deleted; the instance carries a finalizer for
//! that, and the claim a label with the instance's uid, so the instance
//! finds its claims whatever its status lists. A slot that comes to refer to
//! another resource there gets its new claim once the old one is gone.
//! Without a grant the instance renders nothing and reports `NotGranted`,
//! naming the namespaces.
//!
//! The resource renders each claim's tenancy in its own namespace: the
//! tenancy's objects, owned by the resource, the entries the claim adds to
//! the resource's aggregated lists, and once its `readyWhen` holds, the
//! tenant's outputs in the claim's binding Secret, owned by the claim. The
//! instance copies that Secret into its own namespace, owned by itself, and
//! keeps the copy in sync: the copy holds only the tenant's outputs, never
//! the resource's own. A claim's tenant gets credentials the controller
//! generates once, in the Secret `<claim>-credentials`, owned by the claim.
//!
//! A claim being deleted keeps its finalizer until its tenant is removed:
//! its objects are deleted, then its entries get the operator's marker for
//! removal, and once each one's `gone` holds, after a short settling time
//! so the operator's status is not one from before the marker, the claim
//! goes and its entries leave the lists. While an entry waits there, the
//! object holding its list carries an annotation renewed every so often, so
//! an operator that writes its status only when the object changes writes
//! it again. The resource lists its claims in
//! `status.claims` and their consumers in `status.usedBy`, and cannot be
//! deleted while it has claims.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use appbahn_api::{
    ClaimConsumer, ClaimEntry, Consumer, FIELD_MANAGER, GrantTarget, MANAGED_BY, MANAGER, READY,
    RenderedObject, ResourceClaim, ResourceGrant, ResourceRef, TENANT_FINALIZER,
};
use appbahn_template::tenancy::{CLAIM, Tenancy, aggregate};
use appbahn_template::{
    Applied, FieldPath, Problem, Secrets, Unread, names, objects, secure_random,
};
use k8s_openapi::api::core::v1::{Namespace, Secret};
use k8s_openapi::jiff::Timestamp;
use kube::api::{DeleteParams, DynamicObject, ListParams, Patch, PatchParams};
use kube::runtime::reflector::ObjectRef;
use kube::{Api, Client, Error, ResourceExt};
use serde_json::{Value, json};

use crate::apply::{Applier, Refusal, controlled_by, gvk};
use crate::secrets::{Reads, SecretReader};
use crate::status::State;

/// The reasons of the conditions sharing gives.
pub mod reason {
    /// The claim's tenant is ready and its outputs written.
    pub const READY: &str = "Ready";
    /// The claim's tenant is not ready yet.
    pub const NOT_READY: &str = "NotReady";
    /// The claim is being deleted: its objects go first.
    pub const DELETING: &str = "Deleting";
    /// The claim's objects are gone; its entries wait to leave the lists.
    pub const REMOVING: &str = "Removing";
}

/// How long a claim's removed entries stay in the lists at least, so the
/// operator's status that reports them gone is one it wrote after the
/// marker for removal.
pub const SETTLE: Duration = Duration::from_secs(10);

/// The claims in `namespace`.
pub fn claims_api(client: &Client, namespace: &str) -> Api<ResourceClaim> {
    Api::namespaced(client.clone(), namespace)
}

/// Whether a `ResourceGrant` in `namespace` gives the resource `kind`
/// `name` to the namespace `to`.
pub async fn granted(
    client: &Client,
    namespace: &str,
    resource: &ResourceRef,
    to: &str,
) -> Result<bool, Error> {
    let grants = Api::<ResourceGrant>::namespaced(client.clone(), namespace)
        .list(&ListParams::default())
        .await?;
    let targets: Vec<&GrantTarget> = grants
        .items
        .iter()
        .filter(|g| g.spec.resource == *resource)
        .flat_map(|g| &g.spec.to)
        .collect();
    if targets.is_empty() {
        return Ok(false);
    }
    let labels = Api::<Namespace>::all(client.clone())
        .get_opt(to)
        .await?
        .map(|n| n.metadata.labels.unwrap_or_default())
        .unwrap_or_default();
    Ok(targets.iter().any(|t| t.matches(to, &labels)))
}

/// The label on a claim with the uid of the instance whose tenant it holds,
/// so the instance finds its claims whatever its status lists.
pub const CONSUMER_LABEL: &str = "appbahn.cloud/consumer";

/// What a slot's claim, as found, lets the instance do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// There is none, or it is the instance's tenant of the same resource:
    /// apply it.
    Apply,
    /// It holds another consumer's tenant: refused, with why.
    Taken(String),
    /// It is the instance's tenant of another resource, the one the slot
    /// referred to before: delete it, and wait until it is gone.
    Replace,
    /// It is being deleted: wait until it is gone.
    Going,
}

/// What the claim `existing` lets `consumer` do, for its tenant of
/// `resource`.
pub fn standing(
    existing: Option<&ResourceClaim>,
    resource: &ResourceRef,
    consumer: &ClaimConsumer,
) -> Standing {
    let Some(existing) = existing else {
        return Standing::Apply;
    };
    if existing.spec.consumer != *consumer {
        let held = &existing.spec.consumer;
        return Standing::Taken(format!(
            "the claim {} in the namespace {} exists and holds the tenant of {} {} in the namespace {}",
            existing.name_any(),
            existing.namespace().unwrap_or_default(),
            held.kind,
            held.name,
            held.namespace
        ));
    }
    if existing.metadata.deletion_timestamp.is_some() {
        Standing::Going
    } else if existing.spec.resource != *resource {
        Standing::Replace
    } else {
        Standing::Apply
    }
}

/// Applies the claim `name` on `provider`, a resource as the API server has
/// it, for `consumer`, the instance with the uid `uid`; refuses, with why,
/// when the API server does.
pub async fn apply_claim(
    client: &Client,
    provider: &DynamicObject,
    name: &str,
    (consumer, uid): (&ClaimConsumer, &str),
) -> Result<Result<(), String>, Error> {
    let namespace = provider.namespace().unwrap_or_default();
    let api = claims_api(client, &namespace);
    let types = provider.types.clone().unwrap_or_default();
    let claim = json!({
        "apiVersion": "appbahn.cloud/v1alpha1",
        "kind": "ResourceClaim",
        "metadata": {
            "name": name,
            "namespace": namespace,
            "labels": {MANAGED_BY: MANAGER, CONSUMER_LABEL: uid},
            "finalizers": [TENANT_FINALIZER],
            "ownerReferences": [{
                "apiVersion": types.api_version,
                "kind": types.kind,
                "name": provider.name_any(),
                "uid": provider.uid(),
                "blockOwnerDeletion": true,
            }],
        },
        "spec": {
            "resource": {"kind": types.kind, "name": provider.name_any()},
            "consumer": consumer,
        },
    });
    match api
        .patch(
            name,
            &PatchParams::apply(FIELD_MANAGER).force(),
            &Patch::Apply(&claim),
        )
        .await
    {
        Ok(_) => Ok(Ok(())),
        Err(Error::Api(s)) if (400..500).contains(&s.code) && s.code != 409 => Ok(Err(format!(
            "the claim {name} in the namespace {namespace} cannot be written: {}",
            s.message
        ))),
        Err(e) => Err(e),
    }
}

/// Deletes the claim `name` in `namespace`. When `force`, as when its
/// resource is gone, its finalizer is released too: there is no tenant
/// left to remove.
pub async fn delete_claim(
    client: &Client,
    namespace: &str,
    name: &str,
    force: bool,
) -> Result<(), Error> {
    let api = claims_api(client, namespace);
    match api.delete(name, &DeleteParams::background()).await {
        Ok(_) => {}
        Err(Error::Api(s)) if s.code == 404 => return Ok(()),
        Err(e) => return Err(e),
    }
    if force {
        release_claim(client, namespace, name).await?;
    }
    Ok(())
}

/// Releases a claim's finalizer, so its deletion completes.
pub async fn release_claim(client: &Client, namespace: &str, name: &str) -> Result<(), Error> {
    let api = claims_api(client, namespace);
    let Some(claim) = api.get_opt(name).await? else {
        return Ok(());
    };
    crate::set_finalizers(&api, &claim, &[(TENANT_FINALIZER, false)]).await
}

/// A claim's tenant outputs, from its binding Secret in its namespace,
/// once its `Ready` condition holds; `None` while it does not.
pub async fn tenant_outputs(
    client: &Client,
    claim: &ResourceClaim,
) -> Result<Option<BTreeMap<String, String>>, Error> {
    let source = claim.status.as_ref().and_then(|s| s.binding_secret.clone());
    let (true, Some(source)) = (is_ready(claim), source) else {
        return Ok(None);
    };
    let namespace = claim.namespace().unwrap_or_default();
    let secret = Api::<Secret>::namespaced(client.clone(), &namespace)
        .get_opt(&source)
        .await?;
    Ok(secret.map(crate::secret_text))
}

/// Writes the copy of a tenant's binding Secret, `data` with its `type`,
/// into the instance's namespace as `name`, owned by the instance, as
/// JSON; refuses, with why, a Secret of that name that is not the
/// instance's.
pub async fn copy(
    client: &Client,
    instance: &Value,
    name: &str,
    contract: &str,
    data: &BTreeMap<String, String>,
) -> Result<Result<(), String>, Error> {
    let namespace = instance["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default();
    if let Some(why) = copy_refusal(client, instance, name).await? {
        return Ok(Err(why));
    }
    let api = Api::<Secret>::namespaced(client.clone(), namespace);
    let secret = json!({
        "apiVersion": "v1",
        "kind": "Secret",
        "metadata": {
            "name": name,
            "namespace": namespace,
            "labels": {MANAGED_BY: MANAGER},
            "annotations": {appbahn_api::CONTRACT_ANNOTATION: contract},
            "ownerReferences": [objects::owner(instance)],
        },
        "stringData": data,
    });
    match api
        .patch(
            name,
            &PatchParams::apply(FIELD_MANAGER).force(),
            &Patch::Apply(&secret),
        )
        .await
    {
        Ok(_) => Ok(Ok(())),
        Err(Error::Api(s)) if (400..500).contains(&s.code) && s.code != 409 => Ok(Err(format!(
            "the Secret {name}, which the tenant's credentials are copied to, cannot be written"
        ))),
        Err(e) => Err(e),
    }
}

/// Why the copy of a tenant's binding Secret may not be written as `name`
/// in the namespace of `instance`, as JSON, if it may not: a Secret of that
/// name exists and is not the instance's.
pub async fn copy_refusal(
    client: &Client,
    instance: &Value,
    name: &str,
) -> Result<Option<String>, Error> {
    let namespace = instance["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default();
    let uid = instance["metadata"]["uid"].as_str().unwrap_or_default();
    let api = Api::<Secret>::namespaced(client.clone(), namespace);
    let theirs = api
        .get_opt(name)
        .await?
        .is_some_and(|existing| !controlled_by(&existing, uid));
    Ok(theirs.then(|| {
        format!(
            "the Secret {name}, which the tenant's credentials are copied to, exists and is not this resource's"
        )
    }))
}

/// Deletes the copy `name` of a tenant's credentials in `namespace`, when
/// it is the instance's with the uid `uid`.
pub async fn delete_copy(
    client: &Client,
    namespace: &str,
    name: &str,
    uid: &str,
) -> Result<(), Error> {
    let api = Api::<Secret>::namespaced(client.clone(), namespace);
    let Some(existing) = api.get_opt(name).await? else {
        return Ok(());
    };
    let ours = controlled_by(&existing, uid);
    if ours {
        crate::written(api.delete(name, &DeleteParams::background()).await)?;
    }
    Ok(())
}

/// The claims on the resource `name` of `kind` in `namespace`, sorted by
/// name.
pub async fn claims_on(
    client: &Client,
    namespace: &str,
    kind: &str,
    name: &str,
) -> Result<Vec<ResourceClaim>, Error> {
    let list = match claims_api(client, namespace)
        .list(&ListParams::default())
        .await
    {
        Ok(list) => list.items,
        // The CRD is not installed yet.
        Err(Error::Api(s)) if s.code == 404 => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut claims: Vec<ResourceClaim> = list
        .into_iter()
        .filter(|c| c.spec.resource.kind == kind && c.spec.resource.name == name)
        .collect();
    claims.sort_by_key(ResourceExt::name_any);
    Ok(claims)
}

/// The claims, in every namespace, that hold tenants of the instance with
/// the uid `uid`.
pub async fn claims_by(client: &Client, uid: &str) -> Result<Vec<ResourceClaim>, Error> {
    let params = ListParams::default().labels(&format!("{CONSUMER_LABEL}={uid}"));
    match Api::<ResourceClaim>::all(client.clone())
        .list(&params)
        .await
    {
        Ok(list) => Ok(list.items),
        // The CRD is not installed yet.
        Err(Error::Api(s)) if s.code == 404 => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The consumers of a resource's claims that are not being deleted, as
/// its `usedBy` lists them.
pub fn consumers(claims: &[ResourceClaim]) -> Vec<Consumer> {
    claims
        .iter()
        .filter(|c| c.metadata.deletion_timestamp.is_none())
        .map(|c| Consumer {
            kind: c.spec.consumer.kind.clone(),
            name: c.spec.consumer.name.clone(),
            namespace: Some(c.spec.consumer.namespace.clone()),
        })
        .collect()
}

/// Whether a claim's `Ready` condition holds.
fn is_ready(claim: &ResourceClaim) -> bool {
    claim.status.as_ref().is_some_and(|s| {
        s.conditions
            .iter()
            .any(|c| c.type_ == READY && c.status == "True")
    })
}

/// The claims as the resource's status lists them, each ready as `ready`
/// says, once this reconcile served it, or else as its status says.
pub fn entries(claims: &[ResourceClaim], ready: &BTreeMap<String, bool>) -> Vec<ClaimEntry> {
    claims
        .iter()
        .map(|c| ClaimEntry {
            name: c.name_any(),
            consumer: Consumer {
                kind: c.spec.consumer.kind.clone(),
                name: c.spec.consumer.name.clone(),
                namespace: Some(c.spec.consumer.namespace.clone()),
            },
            ready: ready
                .get(&c.name_any())
                .copied()
                .unwrap_or_else(|| is_ready(c)),
        })
        .collect()
}

/// Where a claim is on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Its tenant is rendered and kept.
    Live,
    /// It is being deleted, and its objects are going.
    Clearing,
    /// Its objects are gone; its entries wait to leave the lists.
    Removing,
}

/// Where a claim is on its way.
pub fn stage(claim: &ResourceClaim) -> Stage {
    if claim.metadata.deletion_timestamp.is_none() {
        return Stage::Live;
    }
    let listed = claim.status.as_ref().is_some_and(|s| !s.objects.is_empty());
    if listed {
        Stage::Clearing
    } else {
        Stage::Removing
    }
}

/// The claim as JSON, as expressions read it, with its `apiVersion` and
/// `kind`.
fn as_value(claim: &ResourceClaim) -> Value {
    let mut value = serde_json::to_value(claim).unwrap_or_default();
    value["apiVersion"] = json!("appbahn.cloud/v1alpha1");
    value["kind"] = json!("ResourceClaim");
    value
}

/// The entries the claims add to each aggregated list, by the id of the
/// manifest whose object holds it: `(field, key, entries)` per list. A
/// claim whose entry does not render is left out, with why, by name.
pub fn aggregated(
    tenancy: &Tenancy,
    instance: &Value,
    deps: &Value,
    claims: &[ResourceClaim],
) -> (Lists, BTreeMap<String, String>) {
    let mut lists = Lists::default();
    let mut problems = BTreeMap::new();
    for aggregated in tenancy.aggregates() {
        let mut entries = Vec::new();
        for claim in claims {
            let removing = stage(claim) == Stage::Removing;
            match tenancy.entry(aggregated, instance, deps, &as_value(claim), removing) {
                Ok(entry) => {
                    entries.push(entry);
                    if removing {
                        lists.removing.insert(aggregated.manifest.clone());
                    }
                }
                Err(problem) => {
                    problems.insert(claim.name_any(), problem.to_string());
                }
            }
        }
        lists
            .lists
            .entry(aggregated.manifest.clone())
            .or_default()
            .push((aggregated.field.clone(), aggregated.key.clone(), entries));
    }
    (lists, problems)
}

/// The aggregated lists of an instance's objects, by manifest id.
#[derive(Debug, Default)]
pub struct Lists {
    /// `(field, key, entries)` per list, by manifest id.
    lists: BTreeMap<String, Vec<(FieldPath, String, Vec<Value>)>>,
    /// The manifests whose object holds an entry marked for removal.
    removing: BTreeSet<String>,
}

/// The annotation an object carries while one of its aggregated lists holds
/// an entry marked for removal: the time it was last renewed, which it is
/// every `SETTLE`. An operator may write the status a `gone` reads only
/// when the object changes, and removing the entry may change nothing it
/// watches: CloudNativePG drops a role and leaves its Cluster as it was, so
/// the role would stay `pending-reconciliation` in its status until some
/// other change. The renewal is that change, and also makes the operator
/// try again a removal it skipped.
pub const REMOVING_ANNOTATION: &str = "appbahn.cloud/removing";

/// Sets the aggregated lists of `lists` in an object the manifest `id`
/// rendered, and the annotation that it holds an entry marked for removal,
/// renewed as of `now`.
pub fn fill(lists: &Lists, id: &str, object: &mut Value, now: Timestamp) {
    for (field, key, entries) in lists.lists.get(id).into_iter().flatten() {
        aggregate(object, field, key, entries.clone());
    }
    if lists.removing.contains(id) {
        let every = i64::try_from(SETTLE.as_secs()).unwrap_or(1);
        let second = now.as_second();
        let renewed = Timestamp::from_second(second - second.rem_euclid(every)).unwrap_or(now);
        object["metadata"]["annotations"][REMOVING_ANNOTATION] = json!(renewed.to_string());
    }
}

/// What serving an instance's claims needs from its reconcile.
pub(crate) struct Serving<'a> {
    pub client: &'a Client,
    pub applier: &'a Applier,
    pub reads: &'a Reads,
    pub reading: ObjectRef<DynamicObject>,
    /// The template's name.
    pub template: &'a str,
    pub tenancy: &'a Tenancy,
    /// The instance, as JSON.
    pub instance: &'a Value,
    pub deps: &'a Value,
    /// The instance's objects, by manifest id, as the API server has them.
    pub observed: &'a BTreeMap<String, Value>,
    /// What the instance applied: the tenancy may read the Secrets its
    /// objects own and those it rendered.
    pub applied: &'a Applied,
}

/// What serving the claims did.
#[derive(Default)]
pub struct Served {
    /// Whether a claim is on its way out, so the instance is reconciled
    /// again soon.
    pub pending: bool,
    /// The consumers whose claims' status changed, as `(namespace, kind,
    /// name)`, to wake.
    pub changed: Vec<(String, String, String)>,
    /// Whether each live claim's tenant is ready now, by the claim's name.
    pub ready: BTreeMap<String, bool>,
}

/// Renders the tenant of each live claim and removes that of each claim
/// being deleted. `problems` are claims whose entries did not render.
pub(crate) async fn serve(
    serving: &Serving<'_>,
    claims: &[ResourceClaim],
    problems: &BTreeMap<String, String>,
) -> Result<Served, Error> {
    let mut served = Served::default();
    for claim in claims {
        let name = claim.name_any();
        let status = match stage(claim) {
            Stage::Live => {
                let (ready, objects, binding) = match problems.get(&name) {
                    Some(problem) => (
                        State::new(
                            "False",
                            reason::NOT_READY,
                            format!("its entry does not render: {problem}"),
                        ),
                        listed(claim),
                        None,
                    ),
                    None => render(serving, claim).await?,
                };
                served.ready.insert(name.clone(), ready.status == "True");
                json!({
                    "conditions": [condition(claim, &ready)],
                    "objects": objects,
                    "bindingSecret": binding,
                })
            }
            Stage::Clearing => {
                served.pending = true;
                let left = clear(serving, claim).await?;
                let message = format!(
                    "its objects are being deleted: {}",
                    left.iter()
                        .map(|o| format!("{} {}", o.kind, o.name))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                json!({
                    "conditions": [condition(claim, &State::new("False", reason::DELETING, message))],
                    "objects": left,
                })
            }
            Stage::Removing => {
                served.pending = true;
                let lists = !serving.tenancy.aggregates().is_empty();
                let since = claim
                    .status
                    .as_ref()
                    .and_then(|s| s.removing_since.as_deref());
                if lists && since.is_none() {
                    let marked = State::new(
                        "False",
                        reason::REMOVING,
                        "its entries are marked for removal".to_owned(),
                    );
                    let status = json!({
                        "conditions": [condition(claim, &marked)],
                        "objects": [],
                        "removingSince": Timestamp::now().to_string(),
                    });
                    patch_status(serving.client, claim, &status).await?;
                    continue;
                }
                let settled = since
                    .and_then(|s| s.parse::<Timestamp>().ok())
                    .is_none_or(|t| Timestamp::now().duration_since(t).unsigned_abs() >= SETTLE);
                if settled && gone(serving, claim)? {
                    tracing::info!(claim = %name, "the claim's tenant is removed; releasing it");
                    release_claim(
                        serving.client,
                        &claim.namespace().unwrap_or_default(),
                        &name,
                    )
                    .await?;
                }
                continue;
            }
        };
        if patch_status(serving.client, claim, &status).await? {
            let c = &claim.spec.consumer;
            served
                .changed
                .push((c.namespace.clone(), c.kind.clone(), c.name.clone()));
        }
    }
    Ok(served)
}

/// The claim's `Ready` condition saying `state`, since when it last said
/// that status.
fn condition(claim: &ResourceClaim, state: &State) -> Value {
    let since = claim
        .status
        .as_ref()
        .and_then(|s| s.conditions.iter().find(|c| c.type_ == READY))
        .filter(|c| c.status == state.status)
        .map_or_else(
            || Timestamp::now().to_string(),
            |c| c.last_transition_time.0.to_string(),
        );
    json!({
        "type": READY,
        "status": state.status,
        "reason": state.reason,
        "message": state.message,
        "lastTransitionTime": since,
        "observedGeneration": claim.metadata.generation,
    })
}

/// Writes these fields of the claim's status, unless it already has them;
/// returns whether it wrote.
async fn patch_status(
    client: &Client,
    claim: &ResourceClaim,
    fields: &Value,
) -> Result<bool, Error> {
    let current = claim
        .status
        .as_ref()
        .map(|s| serde_json::to_value(s).unwrap_or_default())
        .unwrap_or_default();
    let unchanged = fields.as_object().is_some_and(|f| {
        f.iter().all(|(k, v)| {
            let empty = v.is_null() || v.as_array().is_some_and(Vec::is_empty);
            current.get(k).map_or(empty, |c| c == v)
        })
    });
    if unchanged {
        return Ok(false);
    }
    let api = claims_api(client, &claim.namespace().unwrap_or_default());
    match api
        .patch_status(
            &claim.name_any(),
            &PatchParams::default(),
            &Patch::Merge(&json!({"status": fields})),
        )
        .await
    {
        Ok(_) => Ok(true),
        Err(Error::Api(s)) if s.code == 404 => Ok(false),
        Err(e) => Err(e),
    }
}

/// The objects the claim's status lists.
fn listed(claim: &ResourceClaim) -> Vec<RenderedObject> {
    claim
        .status
        .as_ref()
        .map(|s| s.objects.clone())
        .unwrap_or_default()
}

/// Makes sure the claim's tenant has its credentials: the Secret
/// `<claim>-credentials`, created once with a random password and the
/// claim's name as the username, owned by the claim.
async fn credentials(client: &Client, claim: &ResourceClaim) -> Result<String, Error> {
    let namespace = claim.namespace().unwrap_or_default();
    let name = names::credentials(&claim.name_any());
    let api = Api::<Secret>::namespaced(client.clone(), &namespace);
    if api.get_opt(&name).await?.is_some() {
        return Ok(name);
    }
    let secret: Secret = serde_json::from_value(json!({
        "apiVersion": "v1",
        "kind": "Secret",
        "type": "kubernetes.io/basic-auth",
        "metadata": {
            "name": name,
            "namespace": namespace,
            "labels": {MANAGED_BY: MANAGER},
            "ownerReferences": [objects::owner(&as_value(claim))],
        },
        "stringData": {"username": claim.name_any(), "password": secure_random(32)},
    }))
    .map_err(Error::SerdeError)?;
    match api.create(&crate::created_as_manager(), &secret).await {
        Ok(_) => Ok(name),
        Err(Error::Api(s)) if s.code == 409 => Ok(name),
        Err(e) => Err(e),
    }
}

/// Renders and applies a live claim's tenant, deletes the objects it
/// renders no more, and once it is ready writes its outputs to the claim's
/// binding Secret. Returns its `Ready` condition, its objects and the
/// binding Secret's name, once written.
async fn render(
    serving: &Serving<'_>,
    claim: &ResourceClaim,
) -> Result<(State, Vec<RenderedObject>, Option<String>), Error> {
    let namespace = claim.namespace().unwrap_or_default();
    let credentials = credentials(serving.client, claim).await?;
    let claim_value = as_value(claim);
    let mut session = serving.applier.session(
        &namespace,
        objects::owner(serving.instance),
        serving.template,
    );
    let mut reader = SecretReader {
        client: serving.client,
        namespace: namespace.clone(),
        reads: (serving.reads, serving.reading.clone()),
        secrets: Secrets::new(),
        applied: Applied {
            rendered: serving
                .applied
                .rendered
                .iter()
                .cloned()
                .chain([credentials])
                .collect(),
            ..serving.applied.clone()
        },
    };
    let mut observed = serving.observed.clone();
    observed.insert(CLAIM.to_owned(), claim_value.clone());
    let renderer = serving.tenancy.renderer();
    let (instance, deps) = (serving.instance, serving.deps);
    let mut applied: Vec<RenderedObject> = Vec::new();
    let mut failure = None;
    for id in serving.tenancy.ids() {
        let rendered = reader
            .with_secrets(|s| renderer.render_manifest_with(id, instance, deps, &observed, s))
            .await?;
        let objects = match rendered {
            Ok(objects) => objects,
            Err(unread) => {
                failure = Some(unread_state(unread));
                break;
            }
        };
        for object in &objects {
            match session.apply(object).await? {
                Ok(live) => {
                    let mut lives = serde_json::Map::new();
                    lives.insert(String::new(), live.clone());
                    reader.applied(&lives);
                    observed.insert(id.clone(), live);
                    applied.push(objects::entry(object));
                }
                Err(Refusal::Conflict(m) | Refusal::Invalid(m) | Refusal::Refused(m)) => {
                    failure = Some(State::new("False", reason::NOT_READY, m));
                }
            }
        }
        if failure.is_some() {
            break;
        }
    }
    let mut objects = applied.clone();
    for entry in listed(claim) {
        if applied.iter().any(|a| a.same_object(&entry)) {
            continue;
        }
        // While a manifest does not render, the objects it rendered before
        // stay.
        let stale = failure.is_none();
        if session.settle(&entry, stale).await? {
            objects.push(entry);
        }
    }
    if let Some(failure) = failure {
        return Ok((failure, objects, None));
    }
    match renderer.ready(instance, deps, &observed) {
        Ok(true) => {}
        Ok(false) => {
            let message = format!(
                "${{{}}} does not hold yet",
                renderer.ready_when().unwrap_or_default().trim()
            );
            return Ok((
                State::new("False", reason::NOT_READY, message),
                objects,
                None,
            ));
        }
        Err(problem) => {
            return Ok((
                State::new("False", reason::NOT_READY, problem.to_string()),
                objects,
                None,
            ));
        }
    }
    let values = match reader
        .with_secrets(|s| renderer.outputs(instance, deps, &observed, s))
        .await?
    {
        Ok(values) => values,
        Err(unread) => return Ok((unread_state(unread), objects, None)),
    };
    let contract = serving.tenancy.contract();
    let binding = names::binding_secret(&claim.name_any(), &contract.name);
    let secret = objects::binding_secret(&binding, &contract.name, &values);
    let mut own =
        serving
            .applier
            .session(&namespace, objects::owner(&claim_value), serving.template);
    if let Err(Refusal::Conflict(m) | Refusal::Invalid(m) | Refusal::Refused(m)) =
        own.apply_binding(&secret, &contract.to_string()).await?
    {
        return Ok((State::new("False", reason::NOT_READY, m), objects, None));
    }
    let ready = State::new(
        "True",
        reason::READY,
        format!("the tenant is ready; its outputs are in the Secret {binding}"),
    );
    Ok((ready, objects, Some(binding)))
}

/// The `Ready` condition of a render that read a Secret it could not.
fn unread_state(unread: Unread) -> State {
    let message = match unread {
        Unread::Problem(
            p @ (Problem::Waiting { .. } | Problem::Failed { .. } | Problem::Secret { .. }),
        ) => p.to_string(),
        Unread::Missing { place, name } => format!("{place} waits for the Secret {name}"),
        Unread::NotAllowed { place, why } => format!("{place} reads {why}"),
        Unread::TooMany => "the tenancy reads too many Secrets".to_owned(),
    };
    State::new("False", reason::NOT_READY, message)
}

/// Deletes the objects a claim being deleted rendered, and returns those
/// that are still there.
async fn clear(serving: &Serving<'_>, claim: &ResourceClaim) -> Result<Vec<RenderedObject>, Error> {
    let namespace = claim.namespace().unwrap_or_default();
    let mut session = serving.applier.session(
        &namespace,
        objects::owner(serving.instance),
        serving.template,
    );
    let mut left = Vec::new();
    for entry in listed(claim) {
        session.settle(&entry, true).await?;
        if exists(serving, &namespace, &entry).await? {
            left.push(entry);
        }
    }
    Ok(left)
}

/// Whether the object `entry` names exists in `namespace`.
async fn exists(
    serving: &Serving<'_>,
    namespace: &str,
    entry: &RenderedObject,
) -> Result<bool, Error> {
    let Some((resource, _)) = serving
        .applier
        .resolve(&gvk(&entry.api_version, &entry.kind))
        .await?
    else {
        return Ok(false);
    };
    let api = Api::<DynamicObject>::namespaced_with(serving.client.clone(), namespace, &resource);
    Ok(api.get_opt(&entry.name).await?.is_some())
}

/// Whether every removed entry of the claim is gone, by each list's `gone`.
fn gone(serving: &Serving<'_>, claim: &ResourceClaim) -> Result<bool, Error> {
    let mut observed = serving.observed.clone();
    observed.insert(CLAIM.to_owned(), as_value(claim));
    for aggregated in serving.tenancy.aggregates() {
        match serving
            .tenancy
            .gone(aggregated, serving.instance, serving.deps, &observed)
        {
            Ok(true) => {}
            Ok(false) => return Ok(false),
            Err(problem) => {
                tracing::info!(claim = %claim.name_any(), %problem, "a removed entry is not known to be gone yet");
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Releases the claims on an instance that is being deleted, or whose
/// namespace is: its tenants go with it.
pub async fn release_all(client: &Client, claims: &[ResourceClaim]) -> Result<(), Error> {
    for claim in claims {
        release_claim(
            client,
            &claim.namespace().unwrap_or_default(),
            &claim.name_any(),
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;

    #[test]
    fn a_slots_claim_for_another_resource_is_replaced_and_one_being_deleted_waited_for() {
        let consumer = ClaimConsumer {
            namespace: "shop".into(),
            kind: "App".into(),
            name: "api".into(),
            slot: "db".into(),
            entry: None,
            binding_secret: "api-db-toy-tenant".into(),
        };
        let on = |name: &str| ResourceRef {
            kind: "Postgres".into(),
            name: name.into(),
        };
        let claim = |resource: ResourceRef, consumer: &ClaimConsumer, deleting: bool| {
            let mut claim = ResourceClaim::new(
                "shop-api-db",
                appbahn_api::ResourceClaimSpec {
                    resource,
                    consumer: consumer.clone(),
                },
            );
            claim.metadata.namespace = Some("data".into());
            if deleting {
                claim.metadata.deletion_timestamp = Some(Time(Timestamp::UNIX_EPOCH));
            }
            claim
        };
        assert_eq!(standing(None, &on("a"), &consumer), Standing::Apply);
        let same = claim(on("a"), &consumer, false);
        assert_eq!(standing(Some(&same), &on("a"), &consumer), Standing::Apply);
        assert_eq!(
            standing(Some(&same), &on("b"), &consumer),
            Standing::Replace
        );
        let going = claim(on("a"), &consumer, true);
        assert_eq!(standing(Some(&going), &on("a"), &consumer), Standing::Going);
        assert_eq!(standing(Some(&going), &on("b"), &consumer), Standing::Going);
        let other = ClaimConsumer {
            name: "web".into(),
            ..consumer.clone()
        };
        for deleting in [false, true] {
            let taken = claim(on("a"), &other, deleting);
            let Standing::Taken(why) = standing(Some(&taken), &on("a"), &consumer) else {
                panic!("another consumer's claim is not taken");
            };
            assert!(why.contains("App web in the namespace shop"), "{why}");
        }
    }

    #[test]
    fn an_object_holding_an_entry_marked_for_removal_is_annotated_anew_every_settle() {
        let entry = json!({"name": "shop-api-db", "ensure": "absent"});
        let lists = |removing: bool| Lists {
            lists: BTreeMap::from([(
                "db".to_owned(),
                vec![(
                    FieldPath::of(&["spec", "roles"]),
                    "name".to_owned(),
                    vec![entry.clone()],
                )],
            )]),
            removing: if removing {
                BTreeSet::from(["db".to_owned()])
            } else {
                BTreeSet::new()
            },
        };
        let at = |second: i64| Timestamp::from_second(second).expect("a time");
        let filled = |lists: &Lists, id: &str, second: i64| {
            let mut object = json!({"metadata": {"name": "shared"}, "spec": {}});
            fill(lists, id, &mut object, at(second));
            object
        };
        let marked = lists(true);
        let object = filled(&marked, "db", 1_000_005);
        assert_eq!(object["spec"]["roles"], json!([entry]));
        assert_eq!(
            object["metadata"]["annotations"][REMOVING_ANNOTATION],
            json!(at(1_000_000).to_string())
        );
        assert_eq!(filled(&marked, "db", 1_000_009), object);
        assert_ne!(filled(&marked, "db", 1_000_010), object);
        assert!(filled(&marked, "other", 1_000_005)["metadata"]["annotations"].is_null());
        assert!(filled(&lists(false), "db", 1_000_005)["metadata"]["annotations"].is_null());
    }
}
