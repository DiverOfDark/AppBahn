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
//! deleted. It renders again on its own once the CRD is installed.
//!
//! Each kind's reconciler keeps the template's status list of its instances
//! current. It stops when its template is deleted, leaving the instances and
//! their objects as they are; applying the template again starts it anew.
//!
//! `secret(name)` reads a Secret in the instance's namespace, fetched when
//! an expression asks for it and never cached, and only one that an object
//! the instance rendered owns, or that the instance rendered itself.
//!
//! The status lists an object before it is first applied, so an object the
//! instance applied is always found again to be deleted when it is rendered
//! no more: a manifest removed from the template, an item removed from a
//! `forEach` list, or an object renamed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use appbahn_api::{
    ACCEPTED, Contract, InstanceRef, OutputStatus, READY, RENDERED, REQUIREMENTS_MET,
    RenderedObject, RequiredCrd, ResourceTemplate, ResourceTemplateSpec, TEMPLATE_LABEL,
};
use appbahn_template::{
    MAX_SECRETS, Problem, Read, Rendered, Renderer, Secrets, Unread, names, objects,
    secret_outputs, with_secrets,
};
use futures::StreamExt;
use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1::Secret;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use k8s_openapi::jiff::Timestamp;
use kube::api::{
    ApiResource, DynamicObject, GroupVersionKind, PartialObjectMeta, Patch, PatchParams,
};
use kube::runtime::controller::{Action, Config};
use kube::runtime::reflector::{ObjectRef, Store};
use kube::runtime::wait::{Condition, conditions};
use kube::runtime::{Controller, WatchStreamExt, watcher};
use kube::{Api, Client, Error, ResourceExt};
use serde_json::{Map, Value, json};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::apply::{Applier, Refusal, gvk};
use crate::requirements::{self, Installed};

/// How often an instance is rendered and applied again without an event,
/// in case a watch missed one.
pub const RESYNC: Duration = Duration::from_secs(600);

/// How long to wait before rendering an instance again after a failure.
pub const RETRY: Duration = Duration::from_secs(5);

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
}

/// A template's renderer, and the uid and generation of the template it was
/// compiled from.
type Compiled = (Option<String>, Option<i64>, Arc<Renderer>);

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
    reads: Arc<SecretReads>,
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
                client,
                templates,
                contracts,
                installed,
                renderers: Mutex::new(HashMap::new()),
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
        let gvk = GroupVersionKind::gvk(&crd.group, &crd.version, &crd.kind);
        let resource = ApiResource::from_gvk_with_plural(&gvk, &crd.plural);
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
            templates
                .iter()
                .any(|t| t.name_any() == r.template && t.spec.crd.crd_name() == *kind)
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

/// The kinds a template's manifests render.
fn rendered_kinds(template: &ResourceTemplate) -> BTreeSet<RenderedKind> {
    template
        .spec
        .manifests
        .iter()
        .filter_map(|m| {
            let api_version = m.template["apiVersion"].as_str()?;
            let kind = m.template["kind"].as_str()?;
            Some((api_version.to_owned(), kind.to_owned()))
        })
        .collect()
}

/// Waits until the kind's CRD is established, then reconciles its instances,
/// and keeps the template's list of them, until stopped or the template is
/// gone. A rendered kind the API server does not serve yet, such as
/// an operator's that is not installed, is looked up again every [`RETRY`];
/// once it is served, the reconciler starts again, watching it too.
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
    // as an operator's, reconciles the instances that read it.
    let reads = ctx.reads.clone();
    let secrets = watcher(
        Api::<PartialObjectMeta<Secret>>::all(ctx.shared.client.clone()),
        watcher::Config::default(),
    )
    .touched_objects()
    .filter_map(|secret| std::future::ready(secret.ok()))
    .flat_map(move |secret| {
        let readers = reads.readers(&secret.namespace().unwrap_or_default(), &secret.name_any());
        futures::stream::iter(readers)
    });
    controller = controller.reconcile_on(secrets);
    let labelled = watcher::Config::default().labels(&format!("{TEMPLATE_LABEL}={}", ctx.template));
    let mut unserved = Vec::new();
    for gvk in ctx
        .rendered
        .iter()
        .map(|(api_version, kind)| gvk(api_version, kind))
    {
        match ctx.shared.applier.resolve(&gvk).await {
            Ok(Some((resource, _))) => {
                let objects = Api::<DynamicObject>::all_with(ctx.shared.client.clone(), &resource);
                controller = controller.owns_with(objects, resource, labelled.clone());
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
    while let Some(result) = results.next().await {
        match result {
            Ok((instance, _)) => tracing::debug!(%instance, "reconciled"),
            Err(kube::runtime::controller::Error::ObjectNotFound(instance)) => {
                tracing::debug!(%instance, "deleted before its reconcile");
            }
            // The kind is gone with its template: stop following it.
            Err(kube::runtime::controller::Error::QueueError(_)) if !ctx.generated() => {
                tracing::info!(kind = %ctx.crd_name, "no template generates the kind any more");
                return;
            }
            Err(error) => tracing::warn!(%error, "an instance's reconcile failed"),
        }
    }
}

/// Returns once the API server serves every kind of `unserved`; never when
/// there is none.
async fn served(ctx: &Context, unserved: Vec<GroupVersionKind>) {
    if unserved.is_empty() {
        return std::future::pending().await;
    }
    loop {
        tokio::time::sleep(RETRY).await;
        let mut all = true;
        for gvk in &unserved {
            all &= matches!(ctx.shared.applier.resolve(gvk).await, Ok(Some(_)));
        }
        if all {
            return;
        }
    }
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

    /// Whether the kind's template still exists and generates it.
    fn generated(&self) -> bool {
        self.template().is_some()
    }
}

fn error_policy(_: Arc<DynamicObject>, error: &Error, _: Arc<Context>) -> Action {
    tracing::warn!(%error, "retrying an instance");
    Action::requeue(retry_after(error))
}

/// How long to wait before retrying a failed reconcile: a write that lost a
/// race with another writer is retried after a second, anything else after
/// [`RETRY`].
fn retry_after(error: &Error) -> Duration {
    match error {
        kube::Error::Api(s) if s.code == 409 => Duration::from_secs(1),
        _ => RETRY,
    }
}

/// A condition as the instance's status holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct State {
    status: &'static str,
    reason: &'static str,
    message: String,
}

impl State {
    fn new(status: &'static str, reason: &'static str, message: impl Into<String>) -> State {
        State {
            status,
            reason,
            message: message.into(),
        }
    }
}

async fn reconcile(instance: Arc<DynamicObject>, ctx: Arc<Context>) -> Result<Action, Error> {
    if instance.metadata.deletion_timestamp.is_some() {
        return Ok(Action::await_change());
    }
    let Some(template) = ctx.shared.templates.get(&ObjectRef::new(&ctx.template)) else {
        return Ok(Action::await_change());
    };
    if template.spec.crd.crd_name() != ctx.crd_name {
        return Ok(Action::await_change());
    }
    if !accepted(&template) {
        // Its check has not run yet, or it failed: the instance keeps the
        // objects it has until the template is accepted again.
        return Ok(Action::requeue(Duration::from_secs(1)));
    }
    let renderer = match ctx.shared.renderer(&template) {
        Ok(r) => r,
        Err(rejection) => {
            tracing::warn!(template = %ctx.template, %rejection, "an accepted template does not compile");
            return Ok(Action::requeue(RETRY));
        }
    };
    // Read afresh: its status lists the objects rendered before, and the
    // cache may not have caught up with the last write of that list.
    let api = ctx.instances(&instance.namespace().unwrap_or_default());
    let Some(instance) = api.get_opt(&instance.name_any()).await? else {
        return Ok(Action::await_change());
    };
    if instance.metadata.deletion_timestamp.is_some() {
        return Ok(Action::await_change());
    }
    let required = &template.spec.required_crds;
    let missing = ctx.shared.installed.missing(required);
    let (status, reason, message) = requirements::condition(required, &missing);
    let requirements = State::new(status, reason, message);
    let outcome = if missing.is_empty() {
        let mut value = serde_json::to_value(&instance).unwrap_or_default();
        value["apiVersion"] = json!(ctx.resource.api_version);
        value["kind"] = json!(ctx.resource.kind);
        render_and_apply(&ctx, &api, &template.spec, &renderer, &instance, &value).await?
    } else {
        unmet(&requirements, &instance)
    };
    // A change to the instance's objects reconciles it, and so does a
    // required CRD installed or removed. What else keeps an instance from
    // being rendered, such as another owner's object of the same name or a
    // refusal, sends no event, so it is tried again soon.
    let settled = !missing.is_empty() || outcome.rendered.status == "True";
    report(&api, &template, &instance, &requirements, outcome).await?;
    Ok(Action::requeue(if settled { RESYNC } else { RETRY }))
}

/// The outcome of an instance whose template requires a CRD that is
/// missing, as `requirements` says: nothing rendered, and the objects its
/// status lists kept as they are.
fn unmet(requirements: &State, instance: &DynamicObject) -> Outcome {
    let listed = RenderedObject::from_status(instance.data.get("status").unwrap_or(&Value::Null));
    let waiting = format!("nothing is rendered while {}", requirements.message);
    Outcome {
        rendered: State::new("False", reason::REQUIREMENTS_NOT_MET, waiting.clone()),
        ready: State::new("False", reason::REQUIREMENTS_NOT_MET, waiting),
        objects: listed.clone(),
        listed,
        outputs: None,
    }
}

impl Context {
    /// The instances of the kind in `namespace`.
    fn instances(&self, namespace: &str) -> Api<DynamicObject> {
        Api::namespaced_with(self.shared.client.clone(), namespace, &self.resource)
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
/// objects the instance renders, the objects its status lists now and, when
/// they were written, its outputs and binding Secret.
struct Outcome {
    rendered: State,
    ready: State,
    objects: Vec<RenderedObject>,
    listed: Vec<RenderedObject>,
    outputs: Option<(Vec<OutputStatus>, String)>,
}

/// The Secrets each instance read with `secret()` in its last reconcile, by
/// their namespace and name.
#[derive(Default)]
struct SecretReads(Mutex<HashMap<SecretName, HashSet<ObjectRef<DynamicObject>>>>);

/// A Secret's namespace and name.
type SecretName = (String, String);

impl SecretReads {
    /// Forgets what `instance` read, before a reconcile reads again.
    fn forget(&self, instance: &ObjectRef<DynamicObject>) {
        let mut reads = self.0.lock().expect("the reads lock");
        reads.retain(|_, readers| {
            readers.remove(instance);
            !readers.is_empty()
        });
    }

    /// Notes that `instance` read the Secret `name` in `namespace`.
    fn note(&self, namespace: &str, name: &str, instance: &ObjectRef<DynamicObject>) {
        self.0
            .lock()
            .expect("the reads lock")
            .entry((namespace.to_owned(), name.to_owned()))
            .or_default()
            .insert(instance.clone());
    }

    /// The instances that read the Secret `name` in `namespace`.
    fn readers(&self, namespace: &str, name: &str) -> Vec<ObjectRef<DynamicObject>> {
        self.0
            .lock()
            .expect("the reads lock")
            .get(&(namespace.to_owned(), name.to_owned()))
            .map(|readers| readers.iter().cloned().collect())
            .unwrap_or_default()
    }
}

/// The Secrets a reconcile's expressions read with `secret()`, each read
/// once, and what decides whether one may be read.
struct SecretReader<'a> {
    client: &'a Client,
    namespace: String,
    /// Where the Secrets the instance reads are noted, and the instance.
    reads: (&'a SecretReads, ObjectRef<DynamicObject>),
    secrets: Secrets,
    /// The uids of the objects the instance applied so far.
    owners: BTreeSet<String>,
    /// The names of the Secrets the instance rendered itself.
    rendered: BTreeSet<String>,
}

impl SecretReader<'_> {
    /// Runs `attempt`, a render, with the Secrets read so far, reading each
    /// Secret it asks for.
    async fn with_secrets<T>(
        &mut self,
        attempt: impl FnMut(&Secrets) -> Result<T, Problem>,
    ) -> Result<Result<T, Unread>, Error> {
        let mut secrets = std::mem::take(&mut self.secrets);
        let this = &*self;
        let rendered = with_secrets(&mut secrets, attempt, |name| async move {
            this.read(&name).await
        })
        .await;
        self.secrets = secrets;
        rendered
    }

    /// Notes the objects of a manifest as the API server has them.
    fn applied(&mut self, lives: &Map<String, Value>) {
        for live in lives.values() {
            if let Some(uid) = live["metadata"]["uid"].as_str() {
                self.owners.insert(uid.to_owned());
            }
            if live["apiVersion"] == "v1"
                && live["kind"] == "Secret"
                && let Some(name) = live["metadata"]["name"].as_str()
            {
                self.rendered.insert(name.to_owned());
            }
        }
    }

    /// Reads the Secret `name`, which an expression named: `name`, or
    /// `<namespace>/<name>`.
    async fn read(&self, name: &str) -> Result<Read, kube::Error> {
        let (namespace, name) = name.split_once('/').unwrap_or((&self.namespace, name));
        if namespace != self.namespace {
            return Ok(Read::NotAllowed(format!(
                "the Secret {name} in the namespace {namespace}; nothing outside the instance's namespace, {}, may be read",
                self.namespace
            )));
        }
        let (reads, instance) = &self.reads;
        reads.note(namespace, name, instance);
        let api = Api::<Secret>::namespaced(self.client.clone(), namespace);
        let secret = match api.get_opt(name).await {
            Ok(Some(secret)) => secret,
            Ok(None) => return Ok(Read::Missing),
            Err(kube::Error::Api(s)) if s.code == 400 || s.code == 422 => {
                return Ok(Read::NotAllowed(format!(
                    "the Secret {name:?}, which is not a valid name"
                )));
            }
            Err(e) => return Err(e),
        };
        let owned = self.rendered.contains(name)
            || secret
                .metadata
                .owner_references
                .iter()
                .flatten()
                .any(|o| self.owners.contains(&o.uid));
        if !owned {
            return Ok(Read::NotAllowed(format!(
                "the Secret {name}, which no object the instance renders owns"
            )));
        }
        Ok(Read::Found(
            secret
                .data
                .unwrap_or_default()
                .into_iter()
                .map(|(k, ByteString(v))| (k, String::from_utf8_lossy(&v).into_owned()))
                .collect(),
        ))
    }
}

/// Renders a manifest, reading the Secrets it reads with `secret()`; a
/// problem becomes the `Rendered` condition to report.
async fn render_manifest(
    renderer: &Renderer,
    id: &str,
    value: &Value,
    observed: &BTreeMap<String, Value>,
    reader: &mut SecretReader<'_>,
) -> Result<Result<Vec<Rendered>, State>, Error> {
    let rendered = reader
        .with_secrets(|secrets| renderer.render_manifest_with(id, value, observed, secrets))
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
    observed: &BTreeMap<String, Value>,
    reader: &mut SecretReader<'_>,
) -> Result<Result<BTreeMap<String, String>, State>, Error> {
    let rendered = reader
        .with_secrets(|secrets| renderer.outputs(value, observed, secrets))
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
/// is rendered no more: its manifest is gone, its item is gone, or its
/// manifest and key now render another object. An object whose manifest
/// cannot tell its items now is kept.
fn stale(
    renderer: &Renderer,
    instance: &Value,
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
    match renderer.keys(&entry.manifest, instance) {
        Ok(None) => entry.key.is_some(),
        Ok(Some(keys)) => entry.key.as_ref().is_none_or(|k| !keys.contains(k)),
        Err(_) => false,
    }
}

impl Shared {
    /// The template's renderer, compiled once per generation.
    fn renderer(
        &self,
        template: &ResourceTemplate,
    ) -> Result<Arc<Renderer>, appbahn_template::Rejection> {
        let name = template.name_any();
        let uid = template.metadata.uid.clone();
        let generation = template.metadata.generation;
        let mut renderers = self.renderers.lock().expect("the renderers lock");
        if let Some((u, g, r)) = renderers.get(&name)
            && *u == uid
            && *g == generation
        {
            return Ok(r.clone());
        }
        let renderer = Arc::new(Renderer::new(&template.spec)?);
        renderers.insert(name, (uid, generation, renderer.clone()));
        Ok(renderer)
    }
}

/// Whether the template's current generation is accepted.
fn accepted(template: &ResourceTemplate) -> bool {
    template.status.as_ref().is_some_and(|s| {
        s.conditions.iter().any(|c| {
            c.type_ == ACCEPTED
                && c.status == "True"
                && c.observed_generation == template.metadata.generation
        })
    })
}

/// Renders and applies each manifest in order, deletes the objects the
/// instance renders no more, then checks readiness. A manifest that cannot
/// be applied holds back the ones that read it, not the others.
async fn render_and_apply(
    ctx: &Context,
    api: &Api<DynamicObject>,
    spec: &ResourceTemplateSpec,
    renderer: &Renderer,
    instance: &DynamicObject,
    value: &Value,
) -> Result<Outcome, Error> {
    let namespace = instance.namespace().unwrap_or_default();
    let owner = objects::owner(value);
    let mut session = ctx.shared.applier.session(&namespace, owner, &ctx.template);
    let mut inventory = Inventory {
        api,
        instance: instance.name_any(),
        listed: RenderedObject::from_status(instance.data.get("status").unwrap_or(&Value::Null)),
    };
    let mut applied: Vec<RenderedObject> = Vec::new();
    let mut observed = BTreeMap::new();
    let mut blocked = BTreeSet::new();
    let mut first: Option<State> = None;
    let reading = ObjectRef::from_obj_with(instance, ctx.resource.clone());
    ctx.reads.forget(&reading);
    let mut reader = SecretReader {
        client: &ctx.shared.client,
        namespace: namespace.clone(),
        reads: (&ctx.reads, reading),
        secrets: Secrets::new(),
        owners: BTreeSet::new(),
        rendered: BTreeSet::new(),
    };
    for id in renderer.ids() {
        if renderer
            .reads(id)
            .is_some_and(|r| r.iter().any(|r| blocked.contains(r)))
        {
            blocked.insert(id.to_owned());
            continue;
        }
        let failure = match render_manifest(renderer, id, value, &observed, &mut reader).await? {
            Ok(objects) => {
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
        let stale = stale(renderer, value, &listed, &applied);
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

    if let Some(rendered) = first {
        let ready = State::new(
            "False",
            reason::NOT_RENDERED,
            format!("not every object is applied: {}", rendered.message),
        );
        return Ok(Outcome {
            rendered,
            ready,
            objects,
            listed,
            outputs: None,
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
    let ready = match (renderer.ready(value, &observed), renderer.ready_when()) {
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
    if ready.status != "True" || renderer.provides().is_empty() {
        return Ok(Outcome {
            rendered,
            ready,
            objects,
            listed,
            outputs: None,
        });
    }
    let (ready, outputs) = match write_outputs(
        &mut session,
        renderer,
        &secret_keys(ctx, spec, renderer),
        instance,
        value,
        &observed,
        &mut reader,
    )
    .await?
    {
        Ok((outputs, binding)) => {
            let ready = State::new(
                "True",
                reason::READY,
                format!("{}; the outputs are in the Secret {binding}", ready.message),
            );
            (ready, Some((outputs, binding)))
        }
        Err(state) => (state, None),
    };
    Ok(Outcome {
        rendered,
        ready,
        objects,
        listed,
        outputs,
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
/// first binding Secret's name, or the `Ready` condition saying why not.
async fn write_outputs(
    session: &mut crate::apply::Session<'_>,
    renderer: &Renderer,
    secret: &BTreeSet<String>,
    instance: &DynamicObject,
    value: &Value,
    observed: &BTreeMap<String, Value>,
    reader: &mut SecretReader<'_>,
) -> Result<Result<(Vec<OutputStatus>, String), State>, Error> {
    let values = match render_outputs(renderer, value, observed, reader).await? {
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
            let is_secret = secret.contains(&name);
            OutputStatus {
                value: (!is_secret).then_some(value),
                secret: is_secret,
                name,
            }
        })
        .collect();
    Ok(Ok((outputs, first.unwrap_or_default())))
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

/// Writes the instance's status, unless it already says the same: the three
/// conditions, in the order they depend on each other, the generation they
/// describe, the objects it renders and, once it rendered, the template and
/// its version.
async fn report(
    api: &Api<DynamicObject>,
    template: &ResourceTemplate,
    instance: &DynamicObject,
    requirements: &State,
    outcome: Outcome,
) -> Result<(), Error> {
    let Outcome {
        rendered,
        ready,
        objects,
        listed,
        outputs,
    } = outcome;
    let generation = instance.metadata.generation;
    let mut current = instance.data.get("status").cloned().unwrap_or(Value::Null);
    if current.is_object() || !listed.is_empty() {
        current["objects"] = json!(listed);
    }
    let now = Timestamp::now().to_string();
    let condition = |type_: &str, state: &State| {
        let existing = current["conditions"]
            .as_array()
            .and_then(|c| c.iter().find(|c| c["type"] == type_));
        let since = existing
            .filter(|c| c["status"] == state.status)
            .and_then(|c| c["lastTransitionTime"].as_str())
            .map_or_else(|| now.clone(), str::to_owned);
        json!({
            "type": type_,
            "status": state.status,
            "reason": state.reason,
            "message": state.message,
            "lastTransitionTime": since,
            "observedGeneration": generation,
        })
    };
    let mut status = json!({
        "conditions": [
            condition(REQUIREMENTS_MET, requirements),
            condition(RENDERED, &rendered),
            condition(READY, &ready),
        ],
        "observedGeneration": generation,
        "objects": objects,
    });
    if rendered.status == "True" {
        status["template"] = json!(template.name_any());
        status["templateVersion"] = json!(template.spec.template_version);
    }
    if let Some((outputs, binding)) = outputs {
        status["outputs"] = json!(outputs);
        status["bindingSecret"] = json!(binding);
    }
    let unchanged = status
        .as_object()
        .is_some_and(|s| s.iter().all(|(k, v)| current.get(k) == Some(v)));
    if unchanged {
        return Ok(());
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
        Ok(_) => Ok(()),
        // Deleted meanwhile.
        Err(kube::Error::Api(s)) if s.code == 404 => Ok(()),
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
    fn a_secret_reconciles_the_instances_that_read_it_last() {
        let web =
            ApiResource::from_gvk(&GroupVersionKind::gvk("templates.example.com", "v1", "Web"));
        let a = ObjectRef::new_with("a", web.clone()).within("prod");
        let b = ObjectRef::new_with("b", web).within("prod");
        let reads = SecretReads::default();
        reads.note("prod", "db-app", &a);
        reads.note("prod", "db-app", &b);
        reads.note("prod", "other", &a);
        let both: HashSet<_> = reads.readers("prod", "db-app").into_iter().collect();
        assert_eq!(both, HashSet::from([a.clone(), b.clone()]));
        reads.forget(&a);
        assert_eq!(reads.readers("prod", "db-app"), [b]);
        assert!(reads.readers("prod", "other").is_empty());
        assert!(reads.readers("dev", "db-app").is_empty());
    }
}
