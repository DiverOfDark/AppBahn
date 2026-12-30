//! The instance reconcilers: one per generated kind, started when its
//! template is accepted, without a restart. Each renders an instance with
//! its template, applies the objects in the order their references ask,
//! deletes the objects it renders no more, and reports `RequirementsMet`,
//! `Rendered`, `Ready` and the objects it rendered in the instance's status.
//! Once the instance is ready, its outputs render and land in a binding
//! Secret per contract its template provides; the status lists them, with
//! the values of those that are not secret.
//!
//! A reconciler watches its instances and, by their metadata only, the
//! objects of every kind its template renders, labelled with the template.
//! A change to one of those objects, its status included, reconciles the
//! instance that owns it: drift is reverted and readiness checked when it
//! happens, not on a timer.
//!
//! While a CRD the template requires is missing, an instance renders
//! nothing and its objects are left as they are: none is applied, none
//! deleted. It renders again on its own once the CRD is installed. So does
//! an instance that has never rendered while its `adopt` names a path its
//! template cannot restore from, with `RequirementsMet=False`, reason
//! `InvalidAdopt`.
//!
//! Each kind's reconciler keeps the template's status list of its instances
//! current. It stops when its template is deleted, leaving the instances and
//! their objects as they are; applying the template again starts it anew.
//! Until then, nothing uses those instances, and [`release_orphans`] lets
//! one that is deleted go.
//!
//! `secret(name)` reads a Secret in the instance's namespace, fetched when
//! an expression asks for it and never cached, and only one that an object
//! the instance rendered owns, or that the instance rendered itself.
//!
//! An instance of a template with secret parameters renders with their
//! values from its parameters Secret, `<instance>-<kind>-parameters`, read
//! only while it is labelled `appbahn.cloud/parameters: "true"` and never
//! written or deleted: it is the user's. A required one that has no value
//! leaves the instance `Rendered=False`, reason `MissingSecretParameter`,
//! with nothing applied. A change to the Secret reconciles the instance:
//! the reconciler watches the labelled Secrets.
//!
//! An instance of a template with slots renders with what fills them, as
//! [`crate::dependencies`] resolves it, and reports `DependenciesReady` and
//! what fills each slot. A resource another uses lists its users in
//! `status.usedBy`, with a finalizer while it has any. A change to either
//! reconciles the other: a resource whose status changed wakes its users,
//! and one that fills its slots with other resources than before wakes
//! them.
//!
//! An instance of a stateful template lists the claims it renders in its
//! status, keeps or purges their data on deletion by its `deletionPolicy`,
//! and reports `DataProtected`, as [`crate::volumes`] says; so does any
//! instance whose `deletionPolicy` is `Retain`. Its claims are among its
//! rendered objects, so a change to one reconciles it.
//!
//! The status lists an object before it is first applied, so an object the
//! instance applied is always found again to be deleted when it is rendered
//! no more: a manifest removed from the template, an item removed from a
//! `forEach` list, or an object renamed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use appbahn_api::{
    CLAIMS_FINALIZER, ClaimEntry, Consumer, Contract, DATA_PROTECTED, DELETE, DEPENDENCIES_READY,
    DependencyStatus, IN_USE_FINALIZER, InstanceRef, MANAGED_BY, MANAGER, OutputStatus,
    PARAMETERS_LABEL, READY, RENDERED, REQUIREMENTS_MET, RETAIN, RenderedObject, RequiredCrd,
    ResourceClaim, ResourceRef, ResourceTemplate, ResourceTemplateSpec, TEMPLATE_LABEL,
    VOLUMES_FINALIZER, VolumeStatus,
};
use appbahn_template::parameters::{ParametersSecret, Unfilled};
use appbahn_template::tenancy::Tenancy;
use appbahn_template::{
    Applied, MAX_SECRETS, Problem, Rendered, Renderer, Secrets, Unread, adopt, names, objects,
    secret_outputs, slots,
};
use futures::StreamExt;
use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1::Secret;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use k8s_openapi::jiff::Timestamp;
use kube::api::{
    ApiResource, DynamicObject, GroupVersionKind, ListParams, PartialObjectMeta, Patch, PatchParams,
};
use kube::runtime::controller::{Action, Config};
use kube::runtime::reflector::{ObjectRef, Store};
use kube::runtime::wait::{Condition, conditions};
use kube::runtime::{Controller, WatchStreamExt, watcher};
use kube::{Api, Client, Error, ResourceExt};
use serde_json::{Map, Value, json};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

use crate::apply::{Applier, Refusal, gvk};
use crate::dependencies::{self, Blocked, Resolution};
use crate::fanout::Fanout;
use crate::requirements::{self, Installed};
use crate::secrets::{Reads, SecretReader};
use crate::sharing::{self, Lists};
use crate::status::{State, accepted};
use crate::watching::Failures;
use crate::{retry, volumes};

/// How often an instance is rendered and applied again without an event,
/// in case a watch missed one.
pub const RESYNC: Duration = Duration::from_secs(600);

/// How long the reconciler waits for more events about an instance before
/// it reconciles it, so one burst of changes costs one reconcile.
const DEBOUNCE: Duration = Duration::from_millis(500);

/// A kind a template renders: its `apiVersion` and `kind`.
type RenderedKind = (String, String);

/// The reasons of an instance's conditions.
pub mod reason {
    /// Every object was rendered and applied.
    pub const RENDERED: &str = "Rendered";
    /// A manifest reads a value that does not exist yet.
    pub const WAITING_FOR_VALUE: &str = "WaitingForValue";
    /// An expression failed, or gave an object that cannot be applied.
    pub const RENDER_FAILED: &str = "RenderFailed";
    /// An object of the same name exists and is not this instance's.
    pub const CONFLICT: &str = "Conflict";
    /// The API server refused an object.
    pub const APPLY_FAILED: &str = "ApplyFailed";
    /// The template's `readyWhen` holds, or it has none and every object is
    /// applied.
    pub const READY: &str = "Ready";
    /// The template's `readyWhen` does not hold yet.
    pub const NOT_READY: &str = "NotReady";
    /// The instance's objects are not all applied.
    pub const NOT_RENDERED: &str = "NotRendered";
    /// An output reads a Secret that no object the instance rendered owns,
    /// or that is in another namespace.
    pub const OUTPUT_NOT_ALLOWED: &str = "OutputNotAllowed";
    /// An output's expression failed.
    pub const OUTPUT_FAILED: &str = "OutputFailed";
    /// A CRD the template requires is missing, so nothing is rendered.
    pub const REQUIREMENTS_NOT_MET: &str = "RequirementsNotMet";
    /// A template's own condition gives no message, so it does not hold.
    pub const CLEAR: &str = "Clear";
    /// A template's own condition's expression failed.
    pub const CONDITION_FAILED: &str = "ConditionFailed";
    /// A secret parameter the template requires has no value: the
    /// instance's parameters Secret does not exist, lacks its key or is not
    /// labelled to be read.
    pub const MISSING_SECRET_PARAMETER: &str = "MissingSecretParameter";
}

/// How often a kind's reconciler compares its instances with the list in
/// its template's status, and notices that the template is gone.
const LISTING: Duration = Duration::from_secs(1);

/// The running reconcilers, by the CRD name of their kind.
pub struct Kinds {
    shared: Arc<Shared>,
    running: Mutex<HashMap<String, Running>>,
}

/// What every kind's reconciler shares.
struct Shared {
    client: Client,
    templates: Store<ResourceTemplate>,
    contracts: Store<Contract>,
    installed: Installed,
    applier: Applier,
    renderers: Mutex<HashMap<String, Compiled>>,
    /// Instances of any kind to reconcile: each kind's reconciler takes
    /// its own.
    wake: broadcast::Sender<ObjectRef<DynamicObject>>,
    /// The Secrets of the cluster, as their metadata: one watch for every
    /// kind's reconciler.
    secrets: Fanout<PartialObjectMeta<Secret>>,
    /// The objects AppBahn rendered, by their kind's API version and kind:
    /// one watch of each kind rendered, from when a reconciler first needs
    /// it until none does.
    rendered: Mutex<HashMap<(String, String), Weak<RenderedWatch>>>,
}

/// The watch of one kind's objects that AppBahn rendered.
type RenderedWatch = Fanout<PartialObjectMeta<DynamicObject>>;

/// A template's renderer and its tenancy's, and the uid and generation of
/// the template they were compiled from.
type Compiled = (
    Option<String>,
    Option<i64>,
    Arc<Renderer>,
    Option<Arc<Tenancy>>,
);

struct Running {
    template: String,
    resource: ApiResource,
    /// The kinds its template renders, whose objects it watches.
    rendered: BTreeSet<RenderedKind>,
    generation: Option<i64>,
    /// The required CRDs missing when it was last triggered.
    missing: Vec<RequiredCrd>,
    /// Counts the reasons to render every instance again.
    trigger: watch::Sender<u64>,
    task: JoinHandle<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Context {
    template: String,
    crd_name: String,
    resource: ApiResource,
    rendered: BTreeSet<RenderedKind>,
    /// The Secrets each instance read with `secret()`.
    reads: Arc<Reads>,
    shared: Arc<Shared>,
}

impl Kinds {
    /// No reconcilers yet; templates are read from `templates`, contracts
    /// from `contracts`, the kinds CRDs serve from `installed`.
    pub fn new(
        client: Client,
        templates: Store<ResourceTemplate>,
        contracts: Store<Contract>,
        installed: Installed,
    ) -> Kinds {
        Kinds {
            shared: Arc::new(Shared {
                applier: Applier::new(client.clone()),
                templates,
                contracts,
                installed,
                renderers: Mutex::new(HashMap::new()),
                wake: broadcast::channel(1024).0,
                secrets: Fanout::start(
                    "watching Secrets",
                    watcher(
                        Api::<PartialObjectMeta<Secret>>::all(client.clone()),
                        watcher::Config::default(),
                    )
                    .default_backoff()
                    .touched_objects(),
                ),
                rendered: Mutex::new(HashMap::new()),
                client,
            }),
            running: Mutex::new(HashMap::new()),
        }
    }

    /// Makes sure the kind of an accepted template has its reconciler, and
    /// that a new generation of the template, or a required CRD installed or
    /// removed, reconciles every instance again. Stops the reconcilers of
    /// kinds no template generates any more.
    pub fn ensure(&self, template: &ResourceTemplate) {
        let name = template.name_any();
        let crd = &template.spec.crd;
        let crd_name = crd.crd_name();
        let resource = crd.api_resource();
        let generation = template.metadata.generation;
        let rendered = rendered_kinds(template);
        let missing: Vec<RequiredCrd> = self
            .shared
            .installed
            .missing(&template.spec.required_crds)
            .into_iter()
            .cloned()
            .collect();
        let templates = self.shared.templates.state();
        let mut running = self.running.lock().expect("the kinds lock");
        running.retain(|kind, r| {
            let generated = templates
                .iter()
                .any(|t| t.name_any() == r.template && t.spec.crd.crd_name() == *kind);
            // Stopping the reconciler here can come before it sees on its
            // own that its template is gone, so the line it would log comes
            // from here instead.
            if !generated
                && !r.task.is_finished()
                && !templates.iter().any(|t| t.name_any() == r.template)
            {
                tracing::info!(kind = %kind, template = %r.template, "the template is gone; its instances are left as they are");
            }
            generated
        });
        if let Some(r) = running.get_mut(&crd_name)
            && r.template == name
            && r.resource == resource
            && r.rendered == rendered
            && !r.task.is_finished()
        {
            if r.generation != generation || r.missing != missing {
                r.generation = generation;
                r.missing = missing;
                r.trigger.send_modify(|n| *n += 1);
            }
            return;
        }
        let (trigger, triggers) = watch::channel(0);
        let context = Arc::new(Context {
            template: name.clone(),
            crd_name: crd_name.clone(),
            resource: resource.clone(),
            rendered: rendered.clone(),
            reads: Arc::default(),
            shared: self.shared.clone(),
        });
        let task = tokio::spawn(watch_kind(context, triggers));
        tracing::info!(kind = %crd_name, template = %name, "reconciling instances");
        running.insert(
            crd_name,
            Running {
                template: name,
                resource,
                rendered,
                generation,
                missing,
                trigger,
                task,
            },
        );
    }
}

/// The kinds a template's manifests and its tenancy's render, and Secret
/// when it provides a contract: the instance writes a binding Secret for
/// each, so a deleted or edited one is written again at once.
fn rendered_kinds(template: &ResourceTemplate) -> BTreeSet<RenderedKind> {
    let bindings =
        (!template.spec.provides.is_empty()).then(|| ("v1".to_owned(), "Secret".to_owned()));
    template
        .spec
        .manifests
        .iter()
        .chain(template.spec.tenancy.iter().flat_map(|t| &t.manifests))
        .filter_map(|m| {
            let api_version = m.template["apiVersion"].as_str()?;
            let kind = m.template["kind"].as_str()?;
            Some((api_version.to_owned(), kind.to_owned()))
        })
        .chain(bindings)
        .collect()
}

/// Waits until the kind's CRD is established, then reconciles its instances,
/// and keeps the template's list of them, until stopped or the template is
/// gone. A rendered kind the API server does not serve yet, such as
/// an operator's that is not installed, is looked up again when a CRD is
/// installed, and every [`retry`]; once it is served, the reconciler starts
/// again, watching it too.
async fn watch_kind(ctx: Arc<Context>, triggers: watch::Receiver<u64>) {
    let crds = Api::<CustomResourceDefinition>::all(ctx.shared.client.clone());
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        let crd = crds.get_opt(&ctx.crd_name).await.ok().flatten();
        if conditions::is_crd_established().matches_object(crd.as_ref()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    loop {
        let (controller, unserved) = controller(&ctx, triggers.clone()).await;
        let store = controller.store();
        let results = controller.run(reconcile, error_policy, ctx.clone());
        tokio::select! {
            () = follow(results, &ctx) => return,
            () = list_instances(&ctx, store) => {
                tracing::info!(kind = %ctx.crd_name, template = %ctx.template, "the template is gone; its instances are left as they are");
                return;
            }
            () = served(&ctx, unserved) => {
                tracing::info!(kind = %ctx.crd_name, "every rendered kind is served now; watching them");
            }
            () = wake_providers_of_deleted(&ctx) => return,
        }
    }
}

/// The kind's controller, watching its instances and the objects of every
/// rendered kind the API server serves, with the rendered kinds it does not.
async fn controller(
    ctx: &Context,
    triggers: watch::Receiver<u64>,
) -> (Controller<DynamicObject>, Vec<GroupVersionKind>) {
    let api = Api::<DynamicObject>::all_with(ctx.shared.client.clone(), &ctx.resource);
    let again = futures::stream::unfold(triggers, |mut rx| async move {
        rx.changed().await.ok().map(|()| ((), rx))
    });
    let mut controller =
        Controller::new_with(api, watcher::Config::default(), ctx.resource.clone())
            .with_config(Config::default().debounce(DEBOUNCE))
            .reconcile_all_on(again);
    // A Secret an instance read with `secret()` that it does not own, such
    // as an operator's, reconciles the instances that read it; an
    // instance's parameters Secret, found by its label and mapped to the
    // instance by name, reconciles that instance.
    let reads = ctx.reads.clone();
    let instances = controller.store();
    let (kind, resource) = (ctx.resource.kind.clone(), ctx.resource.clone());
    let secrets = ctx.shared.secrets.subscribe().flat_map(move |secret| {
        let namespace = secret.namespace();
        let name = secret.name_any();
        let mut owners = reads.readers(namespace.as_deref().unwrap_or_default(), &name);
        if secret.labels().get(PARAMETERS_LABEL).map(String::as_str) == Some("true") {
            owners.extend(
                instances
                    .state()
                    .iter()
                    .filter(|i| {
                        i.namespace() == namespace
                            && names::parameters_secret(&i.name_any(), &kind) == name
                    })
                    .map(|i| ObjectRef::from_obj_with(&**i, resource.clone())),
            );
        }
        futures::stream::iter(owners)
    });
    controller = controller.reconcile_on(secrets);
    // An instance another one's reconcile wakes: a user of a resource whose
    // status changed, or a resource that fills a slot.
    let resource = ctx.resource.clone();
    let woken = futures::stream::unfold(ctx.shared.wake.subscribe(), |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(instance) => return Some((instance, rx)),
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
    .filter(move |instance| std::future::ready(instance.dyntype == resource));
    controller = controller.reconcile_on(woken);
    let mut unserved = Vec::new();
    for gvk in ctx
        .rendered
        .iter()
        .map(|(api_version, kind)| gvk(api_version, kind))
    {
        match ctx.shared.applier.resolve(&gvk).await {
            Ok(Some((resource, _))) => {
                // What the instances of this template rendered reconciles
                // the instance that owns it.
                let template = ctx.template.clone();
                let owner = ctx.resource.clone();
                let owners = ctx.shared.rendered(&resource).flat_map(move |object| {
                    let owners: Vec<_> = if object.labels().get(TEMPLATE_LABEL) == Some(&template) {
                        let namespace = object.namespace();
                        object
                            .owner_references()
                            .iter()
                            .filter_map(|o| {
                                ObjectRef::from_owner_ref(namespace.as_deref(), o, owner.clone())
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    futures::stream::iter(owners)
                });
                controller = controller.reconcile_on(owners);
            }
            Ok(None) => unserved.push(gvk),
            Err(error) => {
                tracing::warn!(kind = %ctx.crd_name, rendered = %gvk.kind, %error, "cannot look up a rendered kind");
                unserved.push(gvk);
            }
        }
    }
    (controller, unserved)
}

/// Runs the reconciles until no template generates the kind any more.
async fn follow(
    results: impl futures::Stream<
        Item = Result<
            (ObjectRef<DynamicObject>, Action),
            kube::runtime::controller::Error<Error, watcher::Error>,
        >,
    >,
    ctx: &Context,
) {
    let mut results = std::pin::pin!(results);
    // The queue merges the watches of every kind the instances render: a
    // reconcile that works says nothing of the one that fails, so only a
    // pause in the failures ends one.
    let mut failures = Failures::new("watching instances and what they render");
    while let Some(result) = results.next().await {
        match result {
            Ok((instance, _)) => tracing::debug!(%instance, "reconciled"),
            Err(kube::runtime::controller::Error::ObjectNotFound(instance)) => {
                tracing::debug!(%instance, "deleted before its reconcile");
            }
            // The kind is gone with its template: stop following it.
            Err(kube::runtime::controller::Error::QueueError(_)) if ctx.template().is_none() => {
                tracing::info!(kind = %ctx.crd_name, "no template generates the kind any more");
                return;
            }
            // The error policy logged it.
            Err(kube::runtime::controller::Error::ReconcilerFailed(..)) => {}
            Err(kube::runtime::controller::Error::QueueError(error)) => failures.failed(&error),
            Err(error) => tracing::warn!(%error, "an instance's reconcile failed"),
        }
    }
}

/// Releases, every [`retry`], the in-use and volumes finalizers of each
/// instance being deleted of a kind AppBahn generated that no template
/// generates any more. No reconciler follows such a kind, and no slot can be
/// filled with one of its instances, so none is in use; without this,
/// deleting one, its namespace or its CRD would wait forever. Its volumes
/// are left as they are: with no template, data stays safe, whatever the
/// instance's `deletionPolicy`. Runs until the process ends.
pub async fn release_orphans(client: Client, templates: Store<ResourceTemplate>) {
    // Only the last task to wait for the store is woken when it is ready,
    // and the template controller waits too: ask again until it is.
    loop {
        match tokio::time::timeout(retry(), templates.wait_until_ready()).await {
            Ok(Ok(())) => break,
            Ok(Err(_)) => return,
            Err(_) => {}
        }
    }
    let crds = Api::<CustomResourceDefinition>::all(client.clone());
    // A generated CRD is labelled with its template too; AppBahn's own
    // CRDs are not.
    let generated =
        ListParams::default().labels(&format!("{MANAGED_BY}={MANAGER},{TEMPLATE_LABEL}"));
    loop {
        match crds.list(&generated).await {
            Ok(list) => {
                let templates = templates.state();
                for crd in list.items.iter().filter(|crd| {
                    let name = crd.name_any();
                    !templates.iter().any(|t| t.spec.crd.crd_name() == name)
                }) {
                    tracing::debug!(crd = %crd.name_any(), "no template generates the kind");
                    if let Err(error) = release_orphan(&client, crd).await {
                        tracing::warn!(crd = %crd.name_any(), %error, "releasing the instances of a kind no template generates failed");
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "listing the generated CRDs failed"),
        }
        tokio::time::sleep(retry()).await;
    }
}

/// Releases the in-use and volumes finalizers of each instance of the CRD's
/// kind that is being deleted.
async fn release_orphan(client: &Client, crd: &CustomResourceDefinition) -> Result<(), Error> {
    let Some(version) = crd.spec.versions.iter().find(|v| v.storage) else {
        return Ok(());
    };
    let names = &crd.spec.names;
    let gvk = GroupVersionKind::gvk(&crd.spec.group, &version.name, &names.kind);
    let resource = ApiResource::from_gvk_with_plural(&gvk, &names.plural);
    let instances = match Api::<DynamicObject>::all_with(client.clone(), &resource)
        .list(&ListParams::default())
        .await
    {
        Ok(list) => list.items,
        // The kind is not served, or no more.
        Err(Error::Api(s)) if s.code == 404 => return Ok(()),
        Err(e) => return Err(e),
    };
    for instance in instances.iter().filter(|i| {
        i.metadata.deletion_timestamp.is_some()
            && i.finalizers()
                .iter()
                .any(|f| f == IN_USE_FINALIZER || f == VOLUMES_FINALIZER)
    }) {
        let namespace = instance.namespace().unwrap_or_default();
        tracing::info!(kind = %names.kind, %namespace, instance = %instance.name_any(), "no template generates its kind; releasing it");
        let api = Api::namespaced_with(client.clone(), &namespace, &resource);
        crate::set_finalizers(
            &api,
            instance,
            &[(IN_USE_FINALIZER, false), (VOLUMES_FINALIZER, false)],
        )
        .await?;
    }
    Ok(())
}

/// Returns once the API server serves every kind of `unserved`; never when
/// there is none.
async fn served(ctx: &Context, unserved: Vec<GroupVersionKind>) {
    if unserved.is_empty() {
        return std::future::pending().await;
    }
    let mut installed = ctx.shared.installed.changes();
    loop {
        // A CRD installed is the usual reason; the timer covers kinds served
        // by other means, such as an aggregated API.
        if let Ok(Err(_)) = tokio::time::timeout(retry(), installed.changed()).await {
            tokio::time::sleep(retry()).await;
        }
        let mut all = true;
        for gvk in &unserved {
            all &= matches!(ctx.shared.applier.resolve(gvk).await, Ok(Some(_)));
        }
        if all {
            return;
        }
    }
}

/// Wakes the resources a deleted instance filled its slots with, or named
/// in its reference parameters, so one being deleted that waited until
/// nothing uses it goes at once. Runs until the process ends; never for a
/// template without slots or reference parameters.
async fn wake_providers_of_deleted(ctx: &Context) {
    let requires_slots = ctx.template().is_some_and(|t| {
        !t.spec.requires.is_empty()
            || t.spec
                .parameters
                .as_ref()
                .is_some_and(|p| !appbahn_template::refs::contracts(p).is_empty())
    });
    if requires_slots {
        let api = Api::<DynamicObject>::all_with(ctx.shared.client.clone(), &ctx.resource);
        let events = watcher(api, watcher::Config::default()).default_backoff();
        let mut events = std::pin::pin!(events);
        while let Some(event) = events.next().await {
            if let Ok(watcher::Event::Delete(instance)) = event {
                ctx.shared.wake(filled_with(&instance).iter());
            }
        }
    }
    std::future::pending().await
}

/// Keeps the template's status list of the kind's instances current, until
/// the template is gone or generates another kind.
async fn list_instances(ctx: &Context, store: Store<DynamicObject>) {
    let templates = Api::<ResourceTemplate>::all(ctx.shared.client.clone());
    let mut ready = false;
    loop {
        tokio::time::sleep(LISTING).await;
        let Some(template) = ctx.template() else {
            return;
        };
        if !ready {
            // Until the first list is in, the store knows no instances.
            ready = tokio::time::timeout(LISTING, store.wait_until_ready())
                .await
                .is_ok_and(|r| r.is_ok());
            if !ready {
                continue;
            }
        }
        let mut instances: Vec<InstanceRef> = store
            .state()
            .iter()
            .map(|i| InstanceRef {
                namespace: i.namespace().unwrap_or_default(),
                name: i.name_any(),
            })
            .collect();
        instances.sort();
        let listed = template
            .status
            .as_ref()
            .map(|s| s.instances.as_slice())
            .unwrap_or_default();
        if listed == instances.as_slice() {
            continue;
        }
        let patch = json!({"status": {"instances": instances}});
        if let Err(error) = templates
            .patch_status(
                &ctx.template,
                &PatchParams::default(),
                &Patch::Merge(&patch),
            )
            .await
        {
            tracing::warn!(template = %ctx.template, %error, "listing the instances in the template's status failed");
        }
    }
}

impl Context {
    /// The kind's template, while it exists and generates the kind.
    fn template(&self) -> Option<Arc<ResourceTemplate>> {
        self.shared
            .templates
            .get(&ObjectRef::new(&self.template))
            .filter(|t| t.spec.crd.crd_name() == self.crd_name)
    }
}

fn error_policy(_: Arc<DynamicObject>, error: &Error, _: Arc<Context>) -> Action {
    crate::log_retry(error, "an instance's reconcile failed; retrying");
    Action::requeue(retry_after(error))
}

/// How long to wait before retrying a failed reconcile: a write that lost a
/// race with another writer is retried after a second, anything else after
/// [`retry`].
fn retry_after(error: &Error) -> Duration {
    if crate::lost_race(error) {
        Duration::from_secs(1)
    } else {
        retry()
    }
}

async fn reconcile(instance: Arc<DynamicObject>, ctx: Arc<Context>) -> Result<Action, Error> {
    let Some(template) = ctx.shared.templates.get(&ObjectRef::new(&ctx.template)) else {
        return Ok(Action::await_change());
    };
    if template.spec.crd.crd_name() != ctx.crd_name {
        return Ok(Action::await_change());
    }
    if instance.metadata.deletion_timestamp.is_some() {
        return release(&ctx, &template, &instance).await;
    }
    if !accepted(&template) {
        // Its check has not run yet, or it failed: the instance keeps the
        // objects it has until the template is accepted again.
        return Ok(Action::requeue(Duration::from_secs(1)));
    }
    let (renderer, tenancy) = match ctx.shared.renderer(&template) {
        Ok(r) => r,
        Err(rejection) => {
            tracing::warn!(template = %ctx.template, %rejection, "an accepted template does not compile");
            return Ok(Action::requeue(retry()));
        }
    };
    // Read afresh: its status lists the objects rendered before, and the
    // cache may not have caught up with the last write of that list.
    let api = ctx.instances(&instance.namespace().unwrap_or_default());
    let Some(instance) = api.get_opt(&instance.name_any()).await? else {
        return Ok(Action::await_change());
    };
    if instance.metadata.deletion_timestamp.is_some() {
        return release(&ctx, &template, &instance).await;
    }
    let mut value = serde_json::to_value(&instance).unwrap_or_default();
    value["apiVersion"] = json!(ctx.resource.api_version);
    value["kind"] = json!(ctx.resource.kind);
    let namespace = instance.namespace().unwrap_or_default();
    // An instance takes the finalizer that deletes its claims before it
    // makes one.
    let claims_elsewhere = slots::entries(&template.spec.requires, &value)
        .iter()
        .any(|e| e.elsewhere(&namespace).is_some())
        || !claims_of(&instance).is_empty();
    if claims_elsewhere && !instance.finalizers().iter().any(|f| f == CLAIMS_FINALIZER) {
        crate::set_finalizers(&api, &instance, &[(CLAIMS_FINALIZER, true)]).await?;
        return Ok(Action::await_change());
    }
    let reading = ObjectRef::from_obj_with(&instance, ctx.resource.clone());
    ctx.reads.forget(&reading);
    let inputs = inputs(
        &ctx,
        &template,
        (&renderer, tenancy.as_deref()),
        (&instance, &value),
        &reading,
    )
    .await?;
    let resolution = &inputs.resolution;
    let outcome = match (inputs.unmet, &inputs.filled) {
        (Some(why), _) => unmet(&inputs.requirements, why, &instance),
        (None, Err(refused)) => not_rendered(refused.clone(), &instance),
        (None, Ok(filled)) => {
            render_and_apply(
                &ctx,
                &api,
                &template.spec,
                &renderer,
                &instance,
                (filled, &resolution.deps),
                &inputs.lists,
            )
            .await?
        }
    };
    let rendering = inputs.unmet.is_none() && inputs.filled.is_ok();
    let left = if rendering && outcome.rendered.status != "True" {
        crd_left(&ctx, &template.spec.required_crds).await?
    } else {
        None
    };
    let missing_crd = inputs.missing_crd || left.is_some();
    let requirements = left.unwrap_or_else(|| inputs.requirements.clone());
    let outcome = if missing_crd && rendering {
        // What this reconcile listed before it was refused stays listed, so
        // an object it did apply is still the instance's to delete.
        let listed = outcome.listed;
        Outcome {
            objects: listed.clone(),
            listed,
            ..unmet(&requirements, reason::REQUIREMENTS_NOT_MET, &instance)
        }
    } else {
        outcome
    };
    let served = match &tenancy {
        Some(tenancy) if outcome.rendered.status == "True" => {
            let serving = sharing::Serving {
                client: &ctx.shared.client,
                applier: &ctx.shared.applier,
                reads: &ctx.reads,
                reading: reading.clone(),
                template: &ctx.template,
                tenancy,
                instance: inputs.filled.as_ref().unwrap_or(&value),
                deps: &resolution.deps,
                observed: &outcome.observed,
                applied: &outcome.applied,
            };
            sharing::serve(&serving, &inputs.claims, &inputs.problems).await?
        }
        _ => sharing::Served::default(),
    };
    let held = hold(
        &ctx,
        &api,
        &template,
        (&instance, &value),
        &outcome.objects,
        resolution
            .statuses
            .as_ref()
            .map(|s| claims_elsewhere || s.iter().any(|d| d.claim.is_some())),
    )
    .await?;
    // A change to the instance's objects reconciles it, and so does a
    // required CRD installed or removed, or a change to what fills its
    // slots. What else keeps an instance from being rendered, such as
    // another owner's object of the same name or a refusal, sends no event,
    // so it is tried again soon.
    let settled = (missing_crd || outcome.rendered.status == "True")
        && !served.pending
        && !resolution.pending;
    let before = filled_with(&instance);
    let changed = report(
        &api,
        &template,
        &instance,
        &requirements,
        outcome,
        resolution,
        &Extra {
            used_by: held.used_by.as_deref(),
            storage: held.storage,
            claims: tenancy
                .as_ref()
                .map(|_| sharing::entries(&inputs.claims, &served.ready)),
        },
    )
    .await?;
    let used_by = held.used_by.as_deref().filter(|_| changed);
    wake_others(&ctx, &namespace, &before, resolution, used_by, &served);
    Ok(Action::requeue(if settled { RESYNC } else { retry() }))
}

/// What an instance renders from, read before it renders, and what keeps it
/// from rendering.
struct Inputs {
    /// Whether a CRD the template requires is missing.
    missing_crd: bool,
    /// The `RequirementsMet` condition.
    requirements: State,
    /// The reason nothing renders, while something keeps the instance from
    /// rendering: a missing CRD, an `adopt` its template cannot restore
    /// from, or a slot that blocks it.
    unmet: Option<&'static str>,
    /// What fills the instance's slots; nothing while a CRD is missing or
    /// `adopt` is refused.
    resolution: Resolution,
    /// The claims on the instance, of a template with a tenancy.
    claims: Vec<ResourceClaim>,
    /// The lists the claims give the instance's objects.
    lists: Lists,
    /// The claims whose entries did not render, and why.
    problems: BTreeMap<String, String>,
    /// The instance as its template reads it: with the values of its secret
    /// parameters, from its parameters Secret; or why it has them not.
    filled: Result<Value, State>,
}

/// Reads what the instance renders from: whether its requirements are met,
/// what fills its slots, the claims on it and its secret parameters. Each
/// is read only while nothing before it keeps the instance from rendering.
async fn inputs(
    ctx: &Context,
    template: &ResourceTemplate,
    (renderer, tenancy): (&Renderer, Option<&Tenancy>),
    (instance, value): (&DynamicObject, &Value),
    reading: &ObjectRef<DynamicObject>,
) -> Result<Inputs, Error> {
    let namespace = instance.namespace().unwrap_or_default();
    let required = &template.spec.required_crds;
    let missing = ctx.shared.installed.missing(required);
    let missing_crd = !missing.is_empty();
    let (status, reason, message) = requirements::condition(required, &missing);
    let refusal = refused(&template.spec, value, &missing);
    let resolution = if refusal.is_none() {
        dependencies::resolve(&ctx.shared.kinds(), template, value).await?
    } else {
        Resolution::default()
    };
    for (secret_namespace, secret) in &resolution.secrets {
        ctx.reads.note(secret_namespace, secret, reading);
    }
    let claims = match tenancy {
        Some(_) if !missing_crd => {
            sharing::claims_on(
                &ctx.shared.client,
                &namespace,
                &ctx.resource.kind,
                &instance.name_any(),
            )
            .await?
        }
        _ => Vec::new(),
    };
    let (lists, problems) = match tenancy {
        Some(tenancy) => sharing::aggregated(tenancy, value, &resolution.deps, &claims),
        None => Default::default(),
    };
    let (requirements, unmet) = match (refusal, &resolution.blocked) {
        (Some(refused), _) if missing_crd => {
            (State::new(status, reason, message), Some(refused.reason))
        }
        (Some(Blocked { reason, message }), _) => {
            (State::new("False", reason, message), Some(reason))
        }
        (None, Some(blocked)) => (
            State::new("False", blocked.reason, blocked.message.clone()),
            Some(blocked.reason),
        ),
        (None, None) => (State::new(status, reason, message), None),
    };
    let filled = if unmet.is_none() {
        secret_parameters(ctx, renderer, instance, value).await?
    } else {
        Ok(value.clone())
    };
    Ok(Inputs {
        missing_crd,
        requirements,
        unmet,
        resolution,
        claims,
        lists,
        problems,
        filled,
    })
}

/// What holds an instance's data and its users, as its status says it.
struct Held {
    /// The instance's volumes and whether deleting it keeps their data, of
    /// a stateful template or a deletion policy of `Retain`.
    storage: Option<(Vec<VolumeStatus>, volumes::Protection)>,
    /// The resources that use the instance, of a template that provides a
    /// contract.
    used_by: Option<Vec<Consumer>>,
}

/// Keeps the volumes of an instance that retains its data, finds the
/// resources that use it, and sets the finalizers that follow: for its
/// volumes, for its users, and, once its slots are resolved, `claims`:
/// whether it has claims in other namespaces.
async fn hold(
    ctx: &Context,
    api: &Api<DynamicObject>,
    template: &ResourceTemplate,
    (instance, value): (&DynamicObject, &Value),
    objects: &[RenderedObject],
    claims: Option<bool>,
) -> Result<Held, Error> {
    let spec = &template.spec;
    let namespace = instance.namespace().unwrap_or_default();
    let mut finalizers = Vec::new();
    let policy = volumes::policy(spec, value);
    let storage = if spec.stateful() || policy == RETAIN {
        let found = volumes::claims(&ctx.shared.client, &namespace, objects).await?;
        if policy == RETAIN {
            let origin = format!("{namespace}/{}/{}", ctx.resource.kind, instance.name_any());
            volumes::retain(&ctx.shared.client, &found, &origin).await?;
        }
        finalizers.push((
            VOLUMES_FINALIZER,
            policy == DELETE && spec.renders_volumes(),
        ));
        Some((
            volumes::statuses(&found),
            volumes::protection(spec, policy, adopt::backed_up(spec, value)),
        ))
    } else {
        None
    };
    let used_by = if spec.provides.is_empty() {
        None
    } else {
        let used_by =
            dependencies::consumers(&ctx.shared.kinds(), template, instance, None).await?;
        finalizers.push((IN_USE_FINALIZER, !used_by.is_empty()));
        Some(used_by)
    };
    finalizers.extend(claims.map(|held| (CLAIMS_FINALIZER, held)));
    crate::set_finalizers(api, instance, &finalizers).await?;
    Ok(Held { storage, used_by })
}

/// Reconciles the resources a reconcile of an instance in `namespace`
/// changed something for: those that fill its slots, when they are others
/// than `before`; `used_by`, its users, when its status changed; the
/// consumers whose claims' status changed; and the resources a claim was
/// made on.
fn wake_others(
    ctx: &Context,
    namespace: &str,
    before: &BTreeSet<(String, String, String)>,
    resolution: &Resolution,
    used_by: Option<&[Consumer]>,
    served: &sharing::Served,
) {
    let within = |other: &Option<String>| other.clone().unwrap_or_else(|| namespace.to_owned());
    if let Some(statuses) = &resolution.statuses {
        let after: BTreeSet<_> = statuses
            .iter()
            .map(|d| (within(&d.namespace), d.kind.clone(), d.name.clone()))
            .collect();
        if after != *before {
            ctx.shared.wake(before.union(&after));
        }
    }
    if let Some(used_by) = used_by {
        let users: BTreeSet<_> = used_by
            .iter()
            .map(|c| (within(&c.namespace), c.kind.clone(), c.name.clone()))
            .collect();
        ctx.shared.wake(users.iter());
    }
    ctx.shared.wake(served.changed.iter());
    ctx.shared.wake(resolution.claimed.iter());
}

/// The resources the instance's status lists as filling its slots, as
/// `(namespace, kind, name)`.
fn filled_with(instance: &DynamicObject) -> BTreeSet<(String, String, String)> {
    let own = instance.namespace().unwrap_or_default();
    let status = &instance.data["status"];
    DependencyStatus::from_status(status)
        .into_iter()
        .map(|d| (d.namespace.unwrap_or_else(|| own.clone()), d.kind, d.name))
        .collect()
}

/// The claims in other namespaces the instance's status lists, as
/// `(namespace, claim, the resource's kind and name)`.
fn claims_of(instance: &DynamicObject) -> Vec<(String, String, String, String)> {
    let status = &instance.data["status"];
    DependencyStatus::from_status(status)
        .into_iter()
        .filter_map(|d| Some((d.namespace?, d.claim?, d.kind, d.name)))
        .collect()
}

/// An instance being deleted: first its claims in other namespaces are
/// deleted. Once no other resource uses it, or its namespace is being
/// deleted, its in-use finalizer is released, and the claims on it that are
/// being deleted go without waiting for their tenants' removal; until then
/// its `Ready` condition says what uses it. Then, when its `deletionPolicy`
/// is `Delete`, its volumes are purged before its volumes finalizer is
/// released.
async fn release(
    ctx: &Context,
    template: &ResourceTemplate,
    instance: &DynamicObject,
) -> Result<Action, Error> {
    let holds = |finalizer: &str| instance.finalizers().iter().any(|f| f == finalizer);
    if !holds(IN_USE_FINALIZER) && !holds(VOLUMES_FINALIZER) && !holds(CLAIMS_FINALIZER) {
        return Ok(Action::await_change());
    }
    let namespace = instance.namespace().unwrap_or_default();
    let api = ctx.instances(&namespace);
    if holds(CLAIMS_FINALIZER) {
        let kinds = ctx.shared.kinds();
        // The claims its status lists, and those labelled with its uid, which
        // a status written before a claim was made does not list.
        let found = sharing::claims_by(&ctx.shared.client, &instance.uid().unwrap_or_default())
            .await?
            .into_iter()
            .map(|c| {
                let other = c.namespace().unwrap_or_default();
                (
                    other,
                    c.name_any(),
                    c.spec.resource.kind,
                    c.spec.resource.name,
                )
            });
        let claims: BTreeSet<_> = claims_of(instance).into_iter().chain(found).collect();
        let mut providers = Vec::new();
        for (other, claim, kind, name) in claims {
            // A claim whose resource is gone has no tenant left to remove.
            let resource = ResourceRef { kind, name };
            let gone = dependencies::provider_gone(&kinds, &other, &resource).await?;
            tracing::info!(%claim, namespace = %other, "deleting the claim of a resource being deleted");
            sharing::delete_claim(&ctx.shared.client, &other, &claim, gone).await?;
            providers.push((other, resource.kind, resource.name));
        }
        ctx.shared.wake(providers.iter());
    }
    if holds(IN_USE_FINALIZER) {
        let terminating = dependencies::terminating(&ctx.shared.client, &namespace).await?;
        // One read of the claims on it decides both which go and whether
        // any still uses it: with two reads, a claim deleted between them
        // would be neither released nor a user, and the instance would go,
        // leaving the claim held by its finalizer for ever.
        let claims = if template.spec.tenancy.is_some() {
            sharing::claims_on(
                &ctx.shared.client,
                &namespace,
                &ctx.resource.kind,
                &instance.name_any(),
            )
            .await?
        } else {
            Vec::new()
        };
        // Its tenants go with it: the claims being deleted need not wait
        // for their removal, and in a namespace being deleted none does.
        let going: Vec<_> = claims
            .iter()
            .filter(|c| terminating || c.metadata.deletion_timestamp.is_some())
            .cloned()
            .collect();
        sharing::release_all(&ctx.shared.client, &going).await?;
        let used_by = if terminating {
            Vec::new()
        } else {
            dependencies::consumers(&ctx.shared.kinds(), template, instance, Some(&claims)).await?
        };
        if !used_by.is_empty() {
            in_use(ctx, &api, instance, &used_by).await?;
            return Ok(Action::requeue(retry()));
        }
        tracing::info!(instance = %instance.name_any(), "no resource uses it any more; releasing it");
    }
    let value = serde_json::to_value(instance).unwrap_or_default();
    if holds(VOLUMES_FINALIZER) && volumes::policy(&template.spec, &value) == DELETE {
        let status = &value["status"];
        // The volumes the status lists, and those of the claims among the
        // objects it lists.
        let claims = volumes::claims(
            &ctx.shared.client,
            &namespace,
            &RenderedObject::from_status(status),
        )
        .await?;
        let listed = VolumeStatus::from_status(status);
        let pvs: BTreeSet<String> = listed
            .into_iter()
            .chain(volumes::statuses(&claims))
            .filter_map(|v| v.volume)
            .collect();
        volumes::purge(&ctx.shared.client, &pvs).await?;
    }
    crate::set_finalizers(
        &api,
        instance,
        &[
            (IN_USE_FINALIZER, false),
            (VOLUMES_FINALIZER, false),
            (CLAIMS_FINALIZER, false),
        ],
    )
    .await?;
    Ok(Action::await_change())
}

/// Reports that the instance waits to be deleted until no resource uses
/// it: its `Ready` condition and `usedBy` say which do.
async fn in_use(
    ctx: &Context,
    api: &Api<DynamicObject>,
    instance: &DynamicObject,
    used_by: &[Consumer],
) -> Result<(), Error> {
    let users: Vec<String> = used_by
        .iter()
        .map(|c| match &c.namespace {
            Some(ns) => format!("{} {} in the namespace {ns}", c.kind, c.name),
            None => format!("{} {}", c.kind, c.name),
        })
        .collect();
    let message = format!(
        "deleting it waits until no resource uses it: {}",
        users.join(", ")
    );
    let mut conditions: Vec<Value> = instance.data["status"]["conditions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let ready = json!({
        "type": READY,
        "status": "False",
        "reason": dependencies::reason::IN_USE,
        "message": message,
        "lastTransitionTime": Timestamp::now().to_string(),
        "observedGeneration": instance.metadata.generation,
    });
    let current = conditions.iter().position(|c| c["type"] == READY);
    let same = current.is_some_and(|i| {
        conditions[i]["reason"] == ready["reason"] && conditions[i]["message"] == ready["message"]
    });
    let listed = instance.data["status"]["usedBy"] == json!(used_by);
    if !same {
        // Being deleted, it uses nothing: what fills its slots may go.
        ctx.shared.wake(filled_with(instance).iter());
    }
    if same && listed {
        return Ok(());
    }
    match current {
        Some(i) => conditions[i] = ready,
        None => conditions.push(ready),
    }
    let patch = json!({"status": {"conditions": conditions, "usedBy": used_by}});
    crate::written(
        api.patch_status(
            &instance.name_any(),
            &PatchParams::default(),
            &Patch::Merge(&patch),
        )
        .await,
    )
}

/// The `RequirementsMet` condition of an instance that could not apply an
/// object, when the API server has a CRD of `required` no more, or is
/// deleting it; `None` while it serves them all. The API server takes no
/// object of a CRD it is deleting, and deletes the ones it has, before the
/// watch of the CRDs says so: such an instance waits for the CRD, with the
/// objects its status lists kept as they are.
async fn crd_left(ctx: &Context, required: &[RequiredCrd]) -> Result<Option<State>, Error> {
    if required.is_empty() {
        return Ok(None);
    }
    let installed = &ctx.shared.installed;
    let missing = installed.missing_now(&ctx.shared.client, required).await?;
    if missing.is_empty() {
        return Ok(None);
    }
    let (status, reason, message) = requirements::condition(required, &missing);
    Ok(Some(State::new(status, reason, message)))
}

/// The outcome of an instance whose requirements are not met, as
/// `requirements` says, such as a CRD its template requires that is missing
/// or a slot that waits: nothing rendered, for the reason `why`, and the
/// objects its status lists kept as they are.
fn unmet(requirements: &State, why: &'static str, instance: &DynamicObject) -> Outcome {
    let waiting = nothing_rendered(&requirements.message);
    kept(
        State::new("False", why, waiting.clone()),
        State::new("False", why, waiting),
        instance,
    )
}

/// What keeps an instance, `value` as JSON, from rendering before what
/// fills its slots is read: a CRD its template requires that `missing`
/// lists, or, until it first renders, an `adopt` its template cannot restore
/// from. Its reason is the one nothing renders for, and its message the
/// `RequirementsMet` condition's.
pub fn refused(
    spec: &ResourceTemplateSpec,
    value: &Value,
    missing: &[&RequiredCrd],
) -> Option<Blocked> {
    if !missing.is_empty() {
        let (_, _, message) = requirements::condition(&spec.required_crds, missing);
        return Some(Blocked {
            reason: reason::REQUIREMENTS_NOT_MET,
            message,
        });
    }
    // `adopt` counts until the instance first renders: afterwards its data
    // is its own.
    let never_rendered = RenderedObject::from_status(&value["status"]).is_empty();
    let message = never_rendered
        .then(|| adopt::refusal(spec, value))
        .flatten()?;
    Some(Blocked {
        reason: adopt::INVALID_ADOPT,
        message,
    })
}

/// The message of the `Rendered` condition of an instance that renders
/// nothing while `why`, its `RequirementsMet` condition's message, holds.
pub fn nothing_rendered(why: &str) -> String {
    format!("nothing is rendered while {why}")
}

/// The outcome of an instance that cannot render, as `rendered` says, such
/// as one missing a secret parameter: nothing applied, and the objects its
/// status lists kept as they are.
fn not_rendered(rendered: State, instance: &DynamicObject) -> Outcome {
    let ready = not_applied(&rendered);
    kept(rendered, ready, instance)
}

/// The outcome of an instance that applies nothing, with the objects its
/// status lists kept as they are.
fn kept(rendered: State, ready: State, instance: &DynamicObject) -> Outcome {
    let listed = RenderedObject::from_status(&instance.data["status"]);
    Outcome {
        rendered,
        ready,
        objects: listed.clone(),
        listed,
        outputs: None,
        observed: BTreeMap::new(),
        applied: Applied::default(),
        conditions: None,
    }
}

/// The `Ready` condition of an instance not every object of which is
/// applied, as `rendered` says.
fn not_applied(rendered: &State) -> State {
    State::new(
        "False",
        reason::NOT_RENDERED,
        format!("not every object is applied: {}", rendered.message),
    )
}

/// The instance `value` with the values of its template's secret
/// parameters, read from its parameters Secret, or the `Rendered`
/// condition saying why it cannot render.
async fn secret_parameters(
    ctx: &Context,
    renderer: &Renderer,
    instance: &DynamicObject,
    value: &Value,
) -> Result<Result<Value, State>, Error> {
    let secret = renderer.secret_parameters();
    if secret.list().is_empty() {
        return Ok(Ok(value.clone()));
    }
    let name = names::parameters_secret(&instance.name_any(), &ctx.resource.kind);
    let namespace = instance.namespace().unwrap_or_default();
    let found = Api::<Secret>::namespaced(ctx.shared.client.clone(), &namespace)
        .get_opt(&name)
        .await?
        .map(|s| ParametersSecret {
            labelled: s.labels().get(PARAMETERS_LABEL).map(String::as_str) == Some("true"),
            data: s
                .data
                .unwrap_or_default()
                .into_iter()
                .map(|(k, ByteString(v))| (k, v))
                .collect(),
        });
    Ok(secret
        .fill_from(value, &name, found.as_ref())
        .map_err(|unfilled| match unfilled {
            Unfilled::Missing(message) => {
                State::new("False", reason::MISSING_SECRET_PARAMETER, message)
            }
            Unfilled::Invalid(message) => State::new("False", reason::RENDER_FAILED, message),
        }))
}

impl Context {
    /// The instances of the kind in `namespace`.
    fn instances(&self, namespace: &str) -> Api<DynamicObject> {
        Api::namespaced_with(self.shared.client.clone(), namespace, &self.resource)
    }
}

impl Shared {
    /// The accepted templates' kinds.
    fn kinds(&self) -> dependencies::Kinds<'_> {
        dependencies::Kinds::new(&self.client, &self.templates)
    }

    /// Reconciles these resources, `(namespace, kind, name)` each, with
    /// their kinds' reconcilers.
    fn wake<'a>(&self, resources: impl Iterator<Item = &'a (String, String, String)>) {
        let kinds = self.kinds();
        for (namespace, kind, name) in resources {
            if let Some(resource) = kinds.resource(kind) {
                // No reconciler is listening when no kind runs: nothing to do.
                let _ = self
                    .wake
                    .send(ObjectRef::new_with(name, resource).within(namespace));
            }
        }
    }
}

/// The objects an instance's status lists, kept as the API server has
/// them.
struct Inventory<'a> {
    api: &'a Api<DynamicObject>,
    instance: String,
    listed: Vec<RenderedObject>,
}

impl Inventory<'_> {
    /// Lists these objects in the instance's status, unless it already
    /// does, before they are applied.
    async fn add(&mut self, entries: &[RenderedObject]) -> Result<(), Error> {
        let mut changed = false;
        for entry in entries {
            match self.listed.iter_mut().find(|l| l.same_object(entry)) {
                Some(listed) if listed == entry => {}
                Some(listed) => {
                    *listed = entry.clone();
                    changed = true;
                }
                None => {
                    self.listed.push(entry.clone());
                    changed = true;
                }
            }
        }
        if changed {
            let patch = json!({"status": {"objects": self.listed}});
            self.api
                .patch_status(
                    &self.instance,
                    &PatchParams::default(),
                    &Patch::Merge(&patch),
                )
                .await?;
        }
        Ok(())
    }
}

/// What a reconcile found: the two conditions after `RequirementsMet`, the
/// objects the instance renders, the objects its status lists now, when
/// they were written, its outputs and its first binding Secret, and, when
/// they rendered, the template's own conditions; and what its claims'
/// tenancy reads: its objects and what decides the Secrets it may read.
struct Outcome {
    rendered: State,
    ready: State,
    objects: Vec<RenderedObject>,
    listed: Vec<RenderedObject>,
    outputs: Option<(Vec<OutputStatus>, Option<String>)>,
    /// The objects applied, by manifest id, as the API server has them.
    observed: BTreeMap<String, Value>,
    /// What was applied, which decides the Secrets the tenancy may read.
    applied: Applied,
    conditions: Option<BTreeMap<String, Reported>>,
}

/// A template's own condition, as the instance's status holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Reported {
    status: &'static str,
    reason: String,
    message: String,
}

/// The template's own conditions over the objects as they exist: each
/// `True` with its message while it gives one, `False` while it gives none,
/// and `Unknown` while it waits for a value or fails.
fn template_conditions(
    renderer: &Renderer,
    value: &Value,
    deps: &Value,
    observed: &BTreeMap<String, Value>,
) -> BTreeMap<String, Reported> {
    renderer
        .conditions(value, deps, observed)
        .into_iter()
        .map(|(type_, message)| {
            let reported = match message {
                Ok(m) if m.is_empty() => Reported {
                    status: "False",
                    reason: reason::CLEAR.to_owned(),
                    message: m,
                },
                Ok(m) => Reported {
                    status: "True",
                    reason: type_.clone(),
                    message: m,
                },
                Err(p @ Problem::Waiting { .. }) => Reported {
                    status: "Unknown",
                    reason: reason::WAITING_FOR_VALUE.to_owned(),
                    message: p.to_string(),
                },
                Err(p) => Reported {
                    status: "Unknown",
                    reason: reason::CONDITION_FAILED.to_owned(),
                    message: p.to_string(),
                },
            };
            (type_, reported)
        })
        .collect()
}

/// Renders a manifest, reading the Secrets it reads with `secret()`; a
/// problem becomes the `Rendered` condition to report.
async fn render_manifest(
    renderer: &Renderer,
    id: &str,
    value: &Value,
    deps: &Value,
    observed: &BTreeMap<String, Value>,
    reader: &mut SecretReader<'_>,
) -> Result<Result<Vec<Rendered>, State>, Error> {
    let rendered = reader
        .with_secrets(|secrets| renderer.render_manifest_with(id, value, deps, observed, secrets))
        .await?;
    let waiting = |message| State::new("False", reason::WAITING_FOR_VALUE, message);
    let failed = |message| State::new("False", reason::RENDER_FAILED, message);
    Ok(rendered.map_err(|unread| match unread {
        Unread::Problem(p @ Problem::Waiting { .. }) => waiting(p.to_string()),
        Unread::Problem(p) => failed(p.to_string()),
        Unread::Missing { place, name } => waiting(format!("{place} waits for the Secret {name}")),
        Unread::NotAllowed { place, why } => failed(format!("{place} reads {why}")),
        Unread::TooMany => failed(format!(
            "manifest {id:?} reads more than {MAX_SECRETS} Secrets"
        )),
    }))
}

/// Renders the outputs, reading the Secrets they read with `secret()`; a
/// problem becomes the `Ready` condition to report.
async fn render_outputs(
    renderer: &Renderer,
    value: &Value,
    deps: &Value,
    observed: &BTreeMap<String, Value>,
    reader: &mut SecretReader<'_>,
) -> Result<Result<BTreeMap<String, String>, State>, Error> {
    let rendered = reader
        .with_secrets(|secrets| renderer.outputs(value, deps, observed, secrets))
        .await?;
    let not_ready = |message| State::new("False", reason::NOT_READY, message);
    let failed = |message| State::new("False", reason::OUTPUT_FAILED, message);
    Ok(rendered.map_err(|unread| match unread {
        Unread::Problem(p @ Problem::Waiting { .. }) => not_ready(p.to_string()),
        Unread::Problem(p) => failed(p.to_string()),
        Unread::Missing { place, name } => {
            not_ready(format!("{place} waits for the Secret {name}"))
        }
        Unread::NotAllowed { place, why } => State::new(
            "False",
            reason::OUTPUT_NOT_ALLOWED,
            format!(
                "{place} reads {why}; outputs read only Secrets that the instance's objects own"
            ),
        ),
        Unread::TooMany => failed(format!("the outputs read more than {MAX_SECRETS} Secrets")),
    }))
}

/// Whether an object the status lists, and this reconcile did not apply,
/// is rendered no more: its manifest is gone or its `includeWhen` no longer
/// holds, its item is gone, or its manifest and key now render another
/// object. An object whose manifest
/// cannot tell its items now is kept.
fn stale(
    renderer: &Renderer,
    instance: &Value,
    deps: &Value,
    entry: &RenderedObject,
    applied: &[RenderedObject],
) -> bool {
    if !renderer.ids().any(|id| id == entry.manifest) {
        return true;
    }
    if applied
        .iter()
        .any(|a| a.manifest == entry.manifest && a.key == entry.key)
    {
        return true;
    }
    if renderer.included(&entry.manifest, instance, deps) == Ok(false) {
        return true;
    }
    match renderer.keys(&entry.manifest, instance, deps) {
        Ok(None) => entry.key.is_some(),
        Ok(Some(keys)) => entry.key.as_ref().is_none_or(|k| !keys.contains(k)),
        Err(_) => false,
    }
}

impl Shared {
    /// The objects of the kind `resource` that AppBahn rendered, as they
    /// change from now on. The kind's watch runs while any such stream
    /// does.
    fn rendered(
        &self,
        resource: &ApiResource,
    ) -> impl futures::Stream<Item = Arc<PartialObjectMeta<DynamicObject>>> + Send + use<> {
        let key = (resource.api_version.clone(), resource.kind.clone());
        let mut watches = self.rendered.lock().expect("the rendered lock");
        watches.retain(|_, w| w.strong_count() > 0);
        let fanout = match watches.get(&key).and_then(Weak::upgrade) {
            Some(fanout) => fanout,
            None => {
                let api = Api::<PartialObjectMeta<DynamicObject>>::all_with(
                    self.client.clone(),
                    resource,
                );
                let fanout = Arc::new(Fanout::start(
                    "watching rendered objects",
                    watcher(api, watcher::Config::default().labels(TEMPLATE_LABEL))
                        .default_backoff()
                        .touched_objects(),
                ));
                watches.insert(key, Arc::downgrade(&fanout));
                fanout
            }
        };
        fanout.subscribe().map(move |object| {
            // The stream holds the watch.
            let _ = &fanout;
            object
        })
    }

    /// The template's renderer, and its tenancy's, compiled once per
    /// generation.
    fn renderer(
        &self,
        template: &ResourceTemplate,
    ) -> Result<(Arc<Renderer>, Option<Arc<Tenancy>>), appbahn_template::Rejection> {
        let name = template.name_any();
        let uid = template.metadata.uid.clone();
        let generation = template.metadata.generation;
        let mut renderers = self.renderers.lock().expect("the renderers lock");
        if let Some((u, g, r, t)) = renderers.get(&name)
            && *u == uid
            && *g == generation
        {
            return Ok((r.clone(), t.clone()));
        }
        let renderer = Arc::new(Renderer::new(&template.spec)?);
        let tenancy = Tenancy::new(&template.spec)?.map(Arc::new);
        renderers.insert(name, (uid, generation, renderer.clone(), tenancy.clone()));
        Ok((renderer, tenancy))
    }
}

/// Renders and applies each manifest in order, with `deps`, what fills the
/// instance's slots, and the entries its claims add to its aggregated
/// `lists`, deletes the objects the instance renders no more, then checks
/// readiness. A manifest that cannot be applied holds back the ones that
/// read it, not the others.
async fn render_and_apply(
    ctx: &Context,
    api: &Api<DynamicObject>,
    spec: &ResourceTemplateSpec,
    renderer: &Renderer,
    instance: &DynamicObject,
    (value, deps): (&Value, &Value),
    lists: &Lists,
) -> Result<Outcome, Error> {
    let namespace = instance.namespace().unwrap_or_default();
    let owner = objects::owner(value);
    let mut session = ctx.shared.applier.session(&namespace, owner, &ctx.template);
    let mut inventory = Inventory {
        api,
        instance: instance.name_any(),
        listed: RenderedObject::from_status(&instance.data["status"]),
    };
    let mut applied: Vec<RenderedObject> = Vec::new();
    let mut observed = BTreeMap::new();
    let mut blocked = BTreeSet::new();
    let mut first: Option<State> = None;
    let reading = ObjectRef::from_obj_with(instance, ctx.resource.clone());
    let mut reader = SecretReader {
        client: &ctx.shared.client,
        namespace: namespace.clone(),
        reads: (&ctx.reads, reading),
        secrets: Secrets::new(),
        applied: Applied::default(),
    };
    for id in renderer.ids() {
        if renderer
            .reads(id)
            .is_some_and(|r| r.iter().any(|r| blocked.contains(r)))
        {
            blocked.insert(id.to_owned());
            continue;
        }
        let failure = match render_manifest(renderer, id, value, deps, &observed, &mut reader)
            .await?
        {
            Ok(mut objects) => {
                for object in &mut objects {
                    sharing::fill(lists, id, &mut object.object, Timestamp::now());
                }
                let entries: Vec<RenderedObject> = objects.iter().map(objects::entry).collect();
                if let Some(message) = objects::clash(&entries, &applied) {
                    State::new("False", reason::RENDER_FAILED, message)
                } else {
                    match apply_all(
                        &mut session,
                        &mut inventory,
                        &objects,
                        &entries,
                        &mut applied,
                    )
                    .await?
                    {
                        Ok(lives) => {
                            reader.applied(&lives);
                            let read = if renderer.has_for_each(id) {
                                Value::Object(lives)
                            } else {
                                lives.into_iter().next().map_or(Value::Null, |(_, v)| v)
                            };
                            observed.insert(id.to_owned(), read);
                            continue;
                        }
                        Err(Refusal::Conflict(m)) => State::new("False", reason::CONFLICT, m),
                        Err(Refusal::Invalid(m)) => State::new("False", reason::RENDER_FAILED, m),
                        Err(Refusal::Refused(m)) => State::new("False", reason::APPLY_FAILED, m),
                    }
                }
            }
            Err(state) => state,
        };
        blocked.insert(id.to_owned());
        first.get_or_insert(failure);
    }

    let mut kept = Vec::new();
    for listed in inventory.listed.clone() {
        if applied.iter().any(|a| a.same_object(&listed)) {
            continue;
        }
        let stale = stale(renderer, value, deps, &listed, &applied);
        if session.settle(&listed, stale).await? {
            kept.push(listed);
        }
    }
    let order: Vec<&str> = renderer.ids().collect();
    let position = |e: &RenderedObject| order.iter().position(|id| *id == e.manifest);
    let count = applied.len();
    let mut objects = applied;
    objects.extend(kept);
    objects.sort_by(|a, b| {
        (position(a).unwrap_or(usize::MAX), &a.key, &a.kind, &a.name).cmp(&(
            position(b).unwrap_or(usize::MAX),
            &b.key,
            &b.kind,
            &b.name,
        ))
    });
    let listed = inventory.listed;
    let conditions = Some(template_conditions(renderer, value, deps, &observed));

    if let Some(rendered) = first {
        let ready = not_applied(&rendered);
        return Ok(Outcome {
            rendered,
            ready,
            objects,
            listed,
            outputs: None,
            observed,
            applied: reader.applied,
            conditions,
        });
    }
    let rendered = State::new(
        "True",
        reason::RENDERED,
        format!(
            "applied {count} {}",
            if count == 1 { "object" } else { "objects" }
        ),
    );
    let ready = match (
        renderer.ready(value, deps, &observed),
        renderer.ready_when(),
    ) {
        (Ok(true), None) => State::new("True", reason::READY, "every object is applied"),
        (Ok(true), Some(e)) => {
            State::new("True", reason::READY, format!("${{{}}} holds", e.trim()))
        }
        (Ok(false), e) => State::new(
            "False",
            reason::NOT_READY,
            format!("${{{}}} does not hold yet", e.unwrap_or_default().trim()),
        ),
        (Err(p), _) => State::new("False", reason::NOT_READY, p.to_string()),
    };
    let (ready, outputs) = if ready.status != "True" || !renderer.has_outputs() {
        (ready, None)
    } else {
        match write_outputs(
            &mut session,
            renderer,
            &secret_keys(ctx, spec, renderer),
            instance,
            (value, deps),
            &observed,
            &mut reader,
        )
        .await?
        {
            Ok((outputs, binding)) => {
                let ready = match &binding {
                    Some(binding) => State::new(
                        "True",
                        reason::READY,
                        format!("{}; the outputs are in the Secret {binding}", ready.message),
                    ),
                    None => ready,
                };
                (ready, Some((outputs, binding)))
            }
            Err(state) => (state, None),
        }
    };
    Ok(Outcome {
        rendered,
        ready,
        objects,
        listed,
        outputs,
        observed,
        applied: reader.applied,
        conditions,
    })
}

/// The output keys that are secret, by the contracts the template provides.
fn secret_keys(
    ctx: &Context,
    spec: &ResourceTemplateSpec,
    renderer: &Renderer,
) -> BTreeSet<String> {
    let found: Vec<_> = renderer
        .provides()
        .iter()
        .filter_map(|c| {
            Some((
                c,
                ctx.shared
                    .contracts
                    .get(&ObjectRef::new(&c.object_name()))?,
            ))
        })
        .collect();
    let contracts: Vec<_> = found.iter().map(|(c, f)| ((*c).clone(), &f.spec)).collect();
    secret_outputs(spec, &contracts)
}

/// Renders the outputs and applies the binding Secret of each contract the
/// template provides; returns the outputs as the status lists them and the
/// first binding Secret's name, if it provides one, or the `Ready`
/// condition saying why not.
async fn write_outputs(
    session: &mut crate::apply::Session<'_>,
    renderer: &Renderer,
    secret: &BTreeSet<String>,
    instance: &DynamicObject,
    (value, deps): (&Value, &Value),
    observed: &BTreeMap<String, Value>,
    reader: &mut SecretReader<'_>,
) -> Result<Result<(Vec<OutputStatus>, Option<String>), State>, Error> {
    let values = match render_outputs(renderer, value, deps, observed, reader).await? {
        Ok(values) => values,
        Err(state) => return Ok(Err(state)),
    };
    let mut first = None;
    for contract in renderer.provides() {
        let name = names::binding_secret(&instance.name_any(), &contract.name);
        let object = objects::binding_secret(&name, &contract.name, &values);
        match session
            .apply_binding(&object, &contract.to_string())
            .await?
        {
            Ok(_) => {}
            Err(Refusal::Conflict(m)) => {
                return Ok(Err(State::new(
                    "False",
                    reason::CONFLICT,
                    format!(
                        "the binding Secret for {contract} is not written: {m}; two instances with the same name provide {contract} in this namespace"
                    ),
                )));
            }
            Err(Refusal::Invalid(m) | Refusal::Refused(m)) => {
                return Ok(Err(State::new("False", reason::APPLY_FAILED, m)));
            }
        }
        first.get_or_insert(name);
    }
    let outputs = values
        .into_iter()
        .map(|(name, value)| {
            let is_secret = secret.contains(&name) || renderer.is_unlisted_output(&name);
            OutputStatus {
                value: (!is_secret).then_some(value),
                secret: is_secret,
                name,
            }
        })
        .collect();
    Ok(Ok((outputs, first)))
}

/// Applies a manifest's objects, and returns them as the API server now
/// has them, by key; the first refusal stops it. The objects that may be
/// written are listed in the instance's status before any is written, so
/// none is ever missing from it; one that is refused, such as another
/// owner's, is never listed, so a refusal that lasts leaves the status
/// alone.
async fn apply_all(
    session: &mut crate::apply::Session<'_>,
    inventory: &mut Inventory<'_>,
    objects: &[Rendered],
    entries: &[RenderedObject],
    applied: &mut Vec<RenderedObject>,
) -> Result<Result<Map<String, Value>, Refusal>, Error> {
    let mut checked = Vec::new();
    let mut refused = None;
    for object in objects {
        match session.check(object).await? {
            Ok(c) => checked.push(c),
            Err(refusal) => {
                refused = Some(refusal);
                break;
            }
        }
    }
    inventory.add(&entries[..checked.len()]).await?;
    let mut lives = Map::new();
    for ((c, object), entry) in checked.into_iter().zip(objects).zip(entries) {
        match session.write(c).await? {
            Ok(live) => {
                lives.insert(object.key.clone().unwrap_or_default(), live);
                applied.push(entry.clone());
            }
            Err(refusal) => return Ok(Err(refusal)),
        }
    }
    Ok(refused.map_or(Ok(lives), Err))
}

/// What else an instance's status reports, for the templates it applies
/// to: the resources that use it, for one that provides a contract, its
/// volumes with its `DataProtected` condition, for one with volumes, and
/// the claims on it, for one with a tenancy.
struct Extra<'a> {
    used_by: Option<&'a [Consumer]>,
    storage: Option<(Vec<VolumeStatus>, volumes::Protection)>,
    claims: Option<Vec<ClaimEntry>>,
}

/// Writes the instance's status, unless it already says the same: the
/// conditions, in the order they depend on each other, the generation they
/// describe, the objects it renders, what fills its slots, the resources
/// that use it, its volumes and, once it rendered, the template and its
/// version. Returns whether it wrote.
async fn report(
    api: &Api<DynamicObject>,
    template: &ResourceTemplate,
    instance: &DynamicObject,
    requirements: &State,
    outcome: Outcome,
    resolution: &Resolution,
    extra: &Extra<'_>,
) -> Result<bool, Error> {
    let Outcome {
        rendered,
        ready,
        objects,
        listed,
        outputs,
        conditions: own,
        ..
    } = outcome;
    let generation = instance.metadata.generation;
    let mut current = instance.data["status"].clone();
    if current.is_object() || !listed.is_empty() {
        current["objects"] = json!(listed);
    }
    let now = Timestamp::now().to_string();
    let written = |type_: &str, status: &str, reason: &str, message: &str| {
        let existing = current["conditions"]
            .as_array()
            .and_then(|c| c.iter().find(|c| c["type"] == type_));
        let since = existing
            .filter(|c| c["status"] == status)
            .and_then(|c| c["lastTransitionTime"].as_str())
            .map_or_else(|| now.clone(), str::to_owned);
        json!({
            "type": type_,
            "status": status,
            "reason": reason,
            "message": message,
            "lastTransitionTime": since,
            "observedGeneration": generation,
        })
    };
    let condition =
        |type_: &str, state: &State| written(type_, state.status, state.reason, &state.message);
    let mut conditions = vec![condition(REQUIREMENTS_MET, requirements)];
    if let Some((status, reason, message)) = &resolution.ready {
        conditions.push(condition(
            DEPENDENCIES_READY,
            &State::new(status, reason, message.clone()),
        ));
    }
    conditions.push(condition(RENDERED, &rendered));
    conditions.push(condition(READY, &ready));
    if let Some((_, (status, reason, message))) = &extra.storage {
        conditions.push(condition(
            DATA_PROTECTED,
            &State::new(status, reason, *message),
        ));
    }
    // The template's own conditions, or, while nothing renders, those the
    // status holds.
    match &own {
        Some(own) => conditions.extend(
            own.iter()
                .map(|(type_, c)| written(type_, c.status, &c.reason, &c.message)),
        ),
        None => conditions.extend(
            current["conditions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| {
                    !c["type"].as_str().is_some_and(|t| {
                        [
                            REQUIREMENTS_MET,
                            DEPENDENCIES_READY,
                            RENDERED,
                            READY,
                            DATA_PROTECTED,
                        ]
                        .contains(&t)
                    })
                })
                .cloned(),
        ),
    }
    let mut status = json!({
        "conditions": conditions,
        "observedGeneration": generation,
        "objects": objects,
    });
    if let Some(statuses) = &resolution.statuses {
        status["dependencies"] = json!(statuses);
    }
    if let Some(used_by) = extra.used_by {
        status["usedBy"] = json!(used_by);
    }
    if let Some((volumes, _)) = &extra.storage {
        status["volumes"] = json!(volumes);
    }
    if let Some(claims) = &extra.claims {
        status["claims"] = json!(claims);
    }
    if rendered.status == "True" {
        status["template"] = json!(template.name_any());
        status["templateVersion"] = json!(template.spec.template_version);
    }
    if let Some((outputs, binding)) = outputs {
        status["outputs"] = json!(outputs);
        if let Some(binding) = binding {
            status["bindingSecret"] = json!(binding);
        }
    }
    let unchanged = status
        .as_object()
        .is_some_and(|s| s.iter().all(|(k, v)| current.get(k) == Some(v)));
    if unchanged {
        return Ok(false);
    }
    if rendered.status != "True" {
        tracing::info!(instance = %instance.name_any(), reason = rendered.reason, message = %rendered.message, "not rendered");
    }
    match api
        .patch_status(
            &instance.name_any(),
            &PatchParams::default(),
            &Patch::Merge(&json!({ "status": status })),
        )
        .await
    {
        Ok(_) => Ok(true),
        // Deleted meanwhile.
        Err(kube::Error::Api(s)) if s.code == 404 => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use appbahn_api::FIELD_MANAGER;

    use super::*;
    use crate::apply::tests::{OWNER, config_map, methods, server, status};

    async fn apply_one(client: Client) -> Result<Result<Map<String, Value>, Refusal>, Error> {
        let web =
            ApiResource::from_gvk(&GroupVersionKind::gvk("templates.example.com", "v1", "Web"));
        let instances = Api::<DynamicObject>::namespaced_with(client.clone(), "prod", &web);
        let mut inventory = Inventory {
            api: &instances,
            instance: "x".into(),
            listed: Vec::new(),
        };
        let applier = Applier::new(client);
        let owner = json!({
            "apiVersion": "templates.example.com/v1", "kind": "Web", "name": "x",
            "uid": OWNER, "controller": true,
        });
        let mut session = applier.session("prod", owner, "web");
        let objects = [Rendered {
            id: "config".into(),
            key: None,
            secret: false,
            object: json!({"apiVersion": "v1", "kind": "ConfigMap",
                           "metadata": {"name": "shop"}, "data": {"a": "b"}}),
            yields: Vec::new(),
        }];
        let entries: Vec<RenderedObject> = objects.iter().map(objects::entry).collect();
        let mut applied = Vec::new();
        apply_all(
            &mut session,
            &mut inventory,
            &objects,
            &entries,
            &mut applied,
        )
        .await
    }

    #[tokio::test]
    async fn an_object_of_another_owner_is_never_listed_in_the_status() {
        let (client, seen) = server(|method, _| match method {
            "GET" => (200, config_map("instance-2", FIELD_MANAGER, "Apply")),
            _ => status(500, "unexpected"),
        });
        let result = apply_one(client).await.expect("an answer");
        assert!(matches!(result, Err(Refusal::Conflict(_))), "{result:?}");
        // No status write: a conflict that lasts does not make the instance
        // change, and so reconcile, again and again.
        assert_eq!(methods(&seen), ["GET"]);
    }

    #[tokio::test]
    async fn an_object_is_listed_in_the_status_before_it_is_written() {
        let (client, seen) = server(|method, nth| match (method, nth) {
            ("GET", _) => status(404, "NotFound"),
            ("PATCH", 0) => (200, config_map(OWNER, "other", "Update")),
            ("POST", _) => (201, config_map(OWNER, FIELD_MANAGER, "Update")),
            ("PATCH", _) => (200, config_map(OWNER, FIELD_MANAGER, "Apply")),
            _ => status(500, "unexpected"),
        });
        let result = apply_one(client).await.expect("an answer");
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(methods(&seen), ["GET", "PATCH", "POST", "PATCH", "PATCH"]);
        let seen = seen.lock().expect("the log");
        assert!(seen[1].1.ends_with("/webs/x/status"), "{}", seen[1].1);
        assert_eq!(seen[1].2["status"]["objects"][0]["name"], "shop");
    }

    #[test]
    fn the_kinds_a_template_renders_are_the_kinds_its_reconciler_watches() {
        let template: ResourceTemplate = serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceTemplate",
            "metadata": {"name": "web"},
            "spec": {
                "crd": {"group": "templates.example.com", "kind": "Web", "plural": "webs", "version": "v1"},
                "templateVersion": "1.0.0",
                "manifests": [
                    {"id": "app", "template": {"apiVersion": "apps/v1", "kind": "Deployment", "metadata": {"name": "a"}}},
                    {"id": "svc", "template": {"apiVersion": "v1", "kind": "Service", "metadata": {"name": "s"}}},
                    {"id": "other", "template": {"apiVersion": "apps/v1", "kind": "Deployment", "metadata": {"name": "b"}}},
                ],
            },
        }))
        .expect("a template");
        let kinds: Vec<_> = rendered_kinds(&template)
            .iter()
            .map(|(api_version, kind)| gvk(api_version, kind))
            .collect();
        assert_eq!(
            kinds,
            [
                GroupVersionKind::gvk("apps", "v1", "Deployment"),
                GroupVersionKind::gvk("", "v1", "Service"),
            ]
        );
    }

    #[test]
    fn a_template_that_provides_a_contract_watches_its_binding_secrets() {
        let template: ResourceTemplate = serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceTemplate",
            "metadata": {"name": "db"},
            "spec": {
                "crd": {"group": "templates.example.com", "kind": "Db", "plural": "dbs", "version": "v1"},
                "templateVersion": "1.0.0",
                "manifests": [
                    {"id": "server", "template": {"apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": "a"}}},
                ],
                "provides": ["toy/v1"],
            },
        }))
        .expect("a template");
        let kinds: Vec<_> = rendered_kinds(&template)
            .iter()
            .map(|(api_version, kind)| gvk(api_version, kind))
            .collect();
        assert_eq!(
            kinds,
            [
                GroupVersionKind::gvk("", "v1", "ConfigMap"),
                GroupVersionKind::gvk("", "v1", "Secret"),
            ]
        );
    }

    #[test]
    fn a_missing_crd_or_an_adopt_refused_before_the_first_render_keeps_an_instance_from_rendering()
    {
        let spec: ResourceTemplateSpec = serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Db", "plural": "dbs", "version": "v1"},
            "templateVersion": "1.0.0",
            "requiredCRDs": [{"apiVersion": "postgresql.cnpg.io/v1", "kind": "Cluster"}],
        }))
        .expect("a template");
        let fresh = json!({"metadata": {"name": "db"}, "spec": {}});
        let missing: Vec<&RequiredCrd> = spec.required_crds.iter().collect();
        assert_eq!(
            refused(&spec, &fresh, &missing),
            Some(Blocked {
                reason: reason::REQUIREMENTS_NOT_MET,
                message: "the CRD of Cluster (postgresql.cnpg.io/v1) is not installed; install its operator".to_owned(),
            })
        );
        assert_eq!(refused(&spec, &fresh, &[]), None);

        let adopting = json!({"metadata": {"name": "db"}, "spec": {"adopt": {"backup": {}}}});
        let refusal = refused(&spec, &adopting, &[]).expect("refused");
        assert_eq!(refusal.reason, adopt::INVALID_ADOPT);
        assert!(
            refusal.message.starts_with("adopt.backup is not a path"),
            "{}",
            refusal.message
        );
        let mut rendered = adopting;
        rendered["status"]["objects"] = json!([{
            "apiVersion": "v1", "kind": "ConfigMap", "name": "db", "manifest": "config",
        }]);
        assert_eq!(
            refused(&spec, &rendered, &[]),
            None,
            "once rendered, its data is its own"
        );
        assert_eq!(
            nothing_rendered("the CRD of Cluster is not installed"),
            "nothing is rendered while the CRD of Cluster is not installed"
        );
    }
}
