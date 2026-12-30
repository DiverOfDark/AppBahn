//! The shared cache: one set of informers, filled with the UI's own
//! read-only credentials, over the namespaces, the templates, the metadata of
//! the CRDs they generated, the instances of every generated kind, also
//! of a kind whose template is gone, the grants and claims that share them,
//! the objects of the kinds the instance view shows in every namespace,
//! whether a template rendered them or an operator created them, with the
//! metadata of the kinds between them, such as ReplicaSets and the kinds
//! templates observe, the metadata and status of the objects of the custom
//! kinds templates render, such as a database operator's cluster, the
//! cluster's events, and cert-manager's Certificates, when cert-manager is
//! installed, the projects, the reclaim policy of each
//! PersistentVolume, and each namespace's saved canvas layout, the one
//! ConfigMap of that name, watched by its name alone so no other ConfigMap is
//! read. Every person's reads come from here,
//! filtered by their access reviews, so the API server's load does not grow
//! with the number of people signed in. Secrets are never watched.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use appbahn_api::{
    ACCEPTED, GENERATED_FROM, MANAGED_BY, MANAGER, Project, ResourceClaim, ResourceGrant,
    ResourceTemplate, TEMPLATE_LABEL,
};
use futures::{FutureExt, Stream, StreamExt};
use k8s_openapi::api::core::v1::{
    ConfigMap, Event, LimitRange, Namespace, PersistentVolume, PersistentVolumeSpec, ResourceQuota,
};
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::api::{ApiResource, DynamicObject, GroupVersionKind};
use kube::core::PartialObjectMeta;
use kube::runtime::reflector::{self, ObjectRef, Store};
use kube::runtime::{WatchStreamExt, watcher};
use kube::{Api, Client, ResourceExt};
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;

use crate::watching::Failures;
use crate::workloads::{self, CERTIFICATE, KINDS, Node, WALKED};

/// The cache, cheap to clone.
#[derive(Clone)]
pub struct Cache {
    templates: Store<ResourceTemplate>,
    namespaces: Store<Namespace>,
    generated: Store<PartialObjectMeta<CustomResourceDefinition>>,
    kinds: Arc<Mutex<HashMap<String, Kind>>>,
    grants: Store<ResourceGrant>,
    claims: Store<ResourceClaim>,
    projects: Store<Project>,
    /// The ResourceQuotas and LimitRanges of every namespace.
    quotas: Store<ResourceQuota>,
    limit_ranges: Store<LimitRange>,
    /// The PersistentVolumes, each with its name and reclaim policy only.
    volumes: Store<PersistentVolume>,
    /// The workloads in every namespace, by kind: the stores of [`KINDS`],
    /// in order.
    workloads: Arc<Vec<Store<DynamicObject>>>,
    /// The metadata of the kinds the walk passes through: the stores of
    /// [`WALKED`], in order.
    walked: Arc<Vec<Store<PartialObjectMeta<DynamicObject>>>>,
    /// The metadata of the kinds accepted templates observe, by group and
    /// kind, which the walk passes through too.
    observed: Arc<Mutex<HashMap<GroupKind, Followed<PartialObjectMeta<DynamicObject>>>>>,
    /// The metadata and status of the custom kinds accepted templates
    /// render, by group and kind, but those the cache holds otherwise.
    rendered: Arc<Mutex<HashMap<GroupKind, Followed<DynamicObject>>>>,
    /// The events of every namespace.
    events: Store<Event>,
    /// The saved canvas layout of every namespace that has one.
    layouts: Store<ConfigMap>,
    /// The namespaces that hold an instance: a change to a workload
    /// elsewhere is not announced.
    with_instances: Arc<RwLock<HashSet<String>>>,
    certificates: Store<DynamicObject>,
    /// Whether the cluster serves Certificates: cert-manager is installed.
    certificates_served: Arc<AtomicBool>,
    /// Wakes the lookups of observed kinds not served yet when a CRD comes
    /// or goes.
    crds_changed: Arc<Notify>,
    changes: watch::Sender<u64>,
}

/// A kind by its API group and name.
type GroupKind = (String, String);

/// A generated kind no template generates any more: its CRD stays, with
/// its instances, until it is removed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Orphan {
    /// The CRD's name, `<plural>.<group>`.
    pub crd_name: String,
    pub kind: String,
    pub group: String,
    /// The template that generated it.
    pub template: String,
    /// How many instances it has, in every namespace.
    pub instances: usize,
}

/// The informer of one generated kind.
struct Kind {
    resource: ApiResource,
    store: Store<DynamicObject>,
    task: JoinHandle<()>,
}

impl Drop for Kind {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The informer of one kind templates observe or render, once the cluster
/// serves it: where it is served, and its store.
struct Followed<K: kube::Resource<DynamicType = ApiResource> + 'static> {
    store: Arc<OnceLock<(ApiResource, Store<K>)>>,
    task: JoinHandle<()>,
}

impl<K: kube::Resource<DynamicType = ApiResource> + 'static> Followed<K> {
    /// Where the cluster serves it and its store, once it does.
    fn store(&self) -> Option<(ApiResource, Store<K>)> {
        self.store.get().cloned()
    }
}

impl<K: kube::Resource<DynamicType = ApiResource> + 'static> Drop for Followed<K> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// How long the cache waits before it looks again for an observed kind the
/// cluster does not serve, at first and at most, unless a CRD comes or goes
/// meanwhile.
const LOOK_AGAIN: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(300));

impl Cache {
    /// Starts the informers with `client`, the UI's own credentials.
    pub fn start(client: Client) -> Cache {
        let (store, writer) = reflector::store();
        let (namespaces, namespace_writer) = reflector::store();
        let (generated, generated_writer) = reflector::store();
        let (grants, grant_writer) = reflector::store();
        let (claims, claim_writer) = reflector::store();
        let (projects, project_writer) = reflector::store();
        let (quotas, quota_writer) = reflector::store();
        let (limit_ranges, limit_range_writer) = reflector::store();
        let (volumes, volume_writer) = reflector::store();
        let (events, event_writer) = reflector::store();
        let (layouts, layout_writer) = reflector::store();
        let workload_writers: Vec<_> = KINDS
            .iter()
            .map(|shape| reflector::store::Writer::new(shape.resource()))
            .collect();
        let walked_writers: Vec<_> = WALKED
            .iter()
            .map(|&kind| reflector::store::Writer::new(workloads::walked_resource(kind)))
            .collect();
        let certificate_writer =
            reflector::store::Writer::new(workloads::walked_resource(CERTIFICATE));
        let (changes, _) = watch::channel(0);
        let cache = Cache {
            templates: store,
            namespaces,
            generated,
            kinds: Arc::new(Mutex::new(HashMap::new())),
            grants,
            claims,
            projects,
            quotas,
            limit_ranges,
            volumes,
            workloads: Arc::new(workload_writers.iter().map(|w| w.as_reader()).collect()),
            walked: Arc::new(walked_writers.iter().map(|w| w.as_reader()).collect()),
            observed: Arc::new(Mutex::new(HashMap::new())),
            rendered: Arc::new(Mutex::new(HashMap::new())),
            events,
            layouts,
            with_instances: Arc::new(RwLock::new(HashSet::new())),
            certificates: certificate_writer.as_reader(),
            certificates_served: Arc::new(AtomicBool::new(false)),
            crds_changed: Arc::new(Notify::new()),
            changes,
        };
        cache.follow_every(&client, grant_writer);
        cache.follow_every(&client, claim_writer);
        cache.follow_every(&client, project_writer);
        cache.follow_every(&client, quota_writer);
        cache.follow_every(&client, limit_range_writer);
        // Of a PersistentVolume, what a namespace's deletion leaves of it.
        let volume_events = reflector::reflector(
            volume_writer,
            watcher(
                Api::<PersistentVolume>::all(client.clone()),
                watcher::Config::default(),
            )
            .default_backoff()
            .modify(|v| {
                v.metadata = kube::api::ObjectMeta {
                    name: v.metadata.name.take(),
                    resource_version: v.metadata.resource_version.take(),
                    uid: v.metadata.uid.take(),
                    ..kube::api::ObjectMeta::default()
                };
                v.spec = Some(PersistentVolumeSpec {
                    persistent_volume_reclaim_policy: v
                        .spec
                        .take()
                        .and_then(|s| s.persistent_volume_reclaim_policy),
                    ..PersistentVolumeSpec::default()
                });
                v.status = None;
            }),
        );
        let this = cache.clone();
        tokio::spawn(async move { this.follow(volume_events, |_| {}).await });
        // Of the ConfigMaps, only those named as the canvas's layout: the
        // UI may read no other.
        let layout_events = reflector::reflector(
            layout_writer,
            watcher(
                Api::<ConfigMap>::all(client.clone()),
                watcher::Config::default()
                    .fields(&format!("metadata.name={}", crate::layout::NAME)),
            )
            .default_backoff()
            .modify(|m| m.metadata.managed_fields = None),
        );
        let this = cache.clone();
        tokio::spawn(async move { this.follow(layout_events, |_| {}).await });
        // The events of every namespace, announced as workloads are: only
        // in a namespace that holds an instance.
        let event_stream = reflector::reflector(
            event_writer,
            watcher(
                Api::<Event>::all(client.clone()),
                watcher::Config::default(),
            )
            .default_backoff()
            .modify(|e| e.metadata.managed_fields = None),
        );
        let this = cache.clone();
        tokio::spawn(async move { this.follow_workloads(event_stream).await });
        // The workloads of every namespace, as an operator creates some of
        // them without a template's labels; slimmed to what the view reads.
        for (shape, writer) in KINDS.iter().zip(workload_writers) {
            let events = reflector::reflector(
                writer,
                watcher(
                    Api::<DynamicObject>::all_with(client.clone(), &shape.resource()),
                    watcher::Config::default(),
                )
                .default_backoff()
                .modify(workloads::trim),
            );
            let this = cache.clone();
            tokio::spawn(async move { this.follow_workloads(events).await });
        }
        // Of the kinds the walk only passes through, the metadata alone.
        for (&kind, writer) in WALKED.iter().zip(walked_writers) {
            let events = reflector::reflector(
                writer,
                watcher(
                    Api::<PartialObjectMeta<DynamicObject>>::all_with(
                        client.clone(),
                        &workloads::walked_resource(kind),
                    ),
                    watcher::Config::default(),
                )
                .default_backoff()
                .modify(|m| m.metadata.managed_fields = None),
            );
            let this = cache.clone();
            tokio::spawn(async move { this.follow_workloads(events).await });
        }
        // A cluster without cert-manager has no Certificates: the watch
        // keeps failing, quietly, until it is installed.
        let certificate_events = reflector::reflector(
            certificate_writer,
            watcher(
                Api::<DynamicObject>::all_with(
                    client.clone(),
                    &workloads::walked_resource(CERTIFICATE),
                ),
                watcher::Config::default(),
            )
            .default_backoff(),
        );
        let this = cache.clone();
        tokio::spawn(async move { this.follow_optional(certificate_events).await });
        cache.follow_every(&client, namespace_writer);
        let generated_events = reflector::reflector(
            generated_writer,
            watcher(
                Api::<PartialObjectMeta<CustomResourceDefinition>>::all(client.clone()),
                watcher::Config::default()
                    .labels(&format!("{MANAGED_BY}={MANAGER},{TEMPLATE_LABEL}")),
            )
            .default_backoff(),
        );
        let this = cache.clone();
        let for_generated = client.clone();
        tokio::spawn(async move {
            this.follow(generated_events, |cache| cache.sync_kinds(&for_generated))
                .await;
        });
        // Any CRD that comes, goes or is established may serve a kind a
        // template observes: the metadata alone tells that one changed.
        let crd_events = watcher(
            Api::<PartialObjectMeta<CustomResourceDefinition>>::all(client.clone()),
            watcher::Config::default(),
        )
        .default_backoff();
        let crds_changed = cache.crds_changed.clone();
        tokio::spawn(async move {
            let mut events = std::pin::pin!(crd_events);
            let mut failures = Failures::new("watching CRDs");
            while let Some(event) = events.next().await {
                if event.is_ok() {
                    failures.worked();
                }
                match event {
                    Ok(watcher::Event::Apply(_) | watcher::Event::Delete(_)) => {
                        crds_changed.notify_waiters();
                    }
                    Ok(_) => {}
                    Err(e) => failures.failed(&e),
                }
            }
        });
        let events = reflector::reflector(
            writer,
            watcher(
                Api::<ResourceTemplate>::all(client.clone()),
                watcher::Config::default(),
            )
            .default_backoff(),
        );
        let this = cache.clone();
        tokio::spawn(async move {
            this.follow(events, |cache| {
                cache.sync_kinds(&client);
                cache.sync_observed(&client);
                cache.sync_rendered(&client);
            })
            .await;
        });
        cache
    }

    /// Keeps the store of `writer` in step with every `K` of the cluster.
    fn follow_every<K>(&self, client: &Client, writer: reflector::store::Writer<K>)
    where
        K: kube::Resource<DynamicType = ()>
            + Clone
            + serde::de::DeserializeOwned
            + std::fmt::Debug
            + Send
            + Sync
            + 'static,
    {
        let events = reflector::reflector(
            writer,
            watcher(Api::<K>::all(client.clone()), watcher::Config::default()).default_backoff(),
        );
        let this = self.clone();
        tokio::spawn(async move { this.follow(events, |_| {}).await });
    }

    /// Drives an informer's events, calling `then` and announcing a change
    /// after each one.
    async fn follow<K>(
        &self,
        events: impl Stream<Item = Result<watcher::Event<K>, watcher::Error>>,
        then: impl Fn(&Cache),
    ) {
        let mut events = std::pin::pin!(events);
        let mut failures = Failures::new("an informer's watch");
        while let Some(event) = events.next().await {
            if event.is_ok() {
                failures.worked();
            }
            match event {
                Ok(watcher::Event::InitApply(_)) => {}
                Ok(_) => {
                    then(self);
                    self.changes.send_modify(|n| *n += 1);
                }
                Err(e) => failures.failed(&e),
            }
        }
    }

    /// Drives a workload informer's events, announcing a change after one
    /// in a namespace that holds an instance, or a new list.
    async fn follow_workloads<K: ResourceExt>(
        &self,
        events: impl Stream<Item = Result<watcher::Event<K>, watcher::Error>>,
    ) {
        let mut events = std::pin::pin!(events);
        let mut failures = Failures::new("an informer's watch");
        while let Some(event) = events.next().await {
            if event.is_ok() {
                failures.worked();
            }
            let object = match &event {
                Ok(watcher::Event::InitApply(_)) => continue,
                Ok(watcher::Event::Apply(o) | watcher::Event::Delete(o)) => Some(o),
                Ok(_) => None,
                Err(e) => {
                    failures.failed(e);
                    continue;
                }
            };
            let relevant = object.is_none_or(|o| {
                o.namespace().is_some_and(|n| {
                    self.with_instances
                        .read()
                        .expect("the namespaces lock")
                        .contains(&n)
                })
            });
            if relevant {
                self.changes.send_modify(|n| *n += 1);
            }
        }
    }

    /// Notes the namespaces that hold an instance.
    fn note_namespaces(&self) {
        let namespaces: HashSet<String> = {
            let kinds = self.kinds.lock().expect("the kinds lock");
            kinds
                .values()
                .flat_map(|k| k.store.state())
                .filter_map(|i| i.namespace())
                .collect()
        };
        *self.with_instances.write().expect("the namespaces lock") = namespaces;
    }

    /// Drives the events of the Certificates' informer, a kind that may
    /// not be installed, announcing a change after each one and noting
    /// whether the kind is served; its failures are logged once, then only
    /// at debug level.
    async fn follow_optional<K>(
        &self,
        events: impl Stream<Item = Result<watcher::Event<K>, watcher::Error>>,
    ) {
        let mut events = std::pin::pin!(events);
        let mut told = false;
        while let Some(event) = events.next().await {
            match event {
                Ok(watcher::Event::InitApply(_)) => {}
                Ok(_) => {
                    told = false;
                    self.certificates_served.store(true, Ordering::Relaxed);
                    self.changes.send_modify(|n| *n += 1);
                }
                Err(e) if told => {
                    tracing::debug!(error = %e, "an optional informer's watch failed")
                }
                Err(e) => {
                    told = true;
                    if self.certificates_served.swap(false, Ordering::Relaxed) {
                        self.changes.send_modify(|n| *n += 1);
                    }
                    tracing::info!(error = %e, "cannot watch an optional kind, such as cert-manager's Certificates; retrying");
                }
            }
        }
    }

    /// Waits until the templates' first list is in.
    pub async fn ready(&self) {
        let _ = self.templates.wait_until_ready().await;
    }

    /// The saved canvas layout of `namespace`, when it has one.
    pub fn layout(&self, namespace: &str) -> Option<Arc<ConfigMap>> {
        self.layouts
            .get(&ObjectRef::new(crate::layout::NAME).within(namespace))
    }

    /// Every template.
    pub fn templates(&self) -> Vec<Arc<ResourceTemplate>> {
        let mut all = self.templates.state();
        all.sort_by_key(|t| t.name_any());
        all
    }

    /// Every project, by name.
    pub fn projects(&self) -> Vec<Arc<Project>> {
        let mut all = self.projects.state();
        all.sort_by_key(|p| p.name_any());
        all
    }

    /// Every ResourceQuota.
    pub fn quotas(&self) -> Vec<Arc<ResourceQuota>> {
        self.quotas.state()
    }

    /// Every LimitRange.
    pub fn limit_ranges(&self) -> Vec<Arc<LimitRange>> {
        self.limit_ranges.state()
    }

    /// The names of the cluster's namespaces, sorted.
    pub fn namespaces(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .namespaces
            .state()
            .iter()
            .map(|n| n.name_any())
            .collect();
        names.sort();
        names
    }

    /// The instances of the kind generated as the CRD `crd_name`, in every
    /// namespace; empty while its informer is not running.
    pub fn instances(&self, crd_name: &str) -> Vec<Arc<DynamicObject>> {
        let kinds = self.kinds.lock().expect("the kinds lock");
        kinds
            .get(crd_name)
            .map(|k| k.store.state())
            .unwrap_or_default()
    }

    /// Whether the cluster serves cert-manager's Certificates.
    pub fn certificates_served(&self) -> bool {
        self.certificates_served.load(Ordering::Relaxed)
    }

    /// The CRD names of the generated kinds the cache follows.
    pub fn kinds(&self) -> Vec<String> {
        let kinds = self.kinds.lock().expect("the kinds lock");
        let mut names: Vec<String> = kinds.keys().cloned().collect();
        names.sort();
        names
    }

    /// The generated kinds no template generates any more, sorted by CRD
    /// name, with their instance counts.
    pub fn orphans(&self) -> Vec<Orphan> {
        let mut orphans: Vec<Orphan> = self
            .orphaned()
            .into_iter()
            .map(|(meta, resource)| {
                let crd_name = meta.name_any();
                Orphan {
                    instances: self.instances(&crd_name).len(),
                    template: meta
                        .labels()
                        .get(TEMPLATE_LABEL)
                        .cloned()
                        .unwrap_or_default(),
                    kind: resource.kind,
                    group: resource.group,
                    crd_name,
                }
            })
            .collect();
        orphans.sort_by(|a, b| a.crd_name.cmp(&b.crd_name));
        orphans
    }

    /// The generated CRDs whose name no template claims, with their kind.
    fn orphaned(
        &self,
    ) -> Vec<(
        Arc<PartialObjectMeta<CustomResourceDefinition>>,
        ApiResource,
    )> {
        let claimed: Vec<String> = self
            .templates
            .state()
            .iter()
            .map(|t| t.spec.crd.crd_name())
            .collect();
        self.generated
            .state()
            .into_iter()
            .filter(|m| !claimed.contains(&m.name_any()))
            .filter_map(|m| {
                let resource = generated_kind(&m)?;
                Some((m, resource))
            })
            .collect()
    }

    /// A receiver that sees a new value after every change.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Follows the kinds of accepted templates and the orphaned kinds, and
    /// stops following the others.
    fn sync_kinds(&self, client: &Client) {
        let mut wanted: HashMap<String, ApiResource> = self
            .templates
            .state()
            .iter()
            .filter(|t| accepted(t))
            .map(|t| (t.spec.crd.crd_name(), t.spec.crd.api_resource()))
            .collect();
        wanted.extend(
            self.orphaned()
                .into_iter()
                .map(|(meta, resource)| (meta.name_any(), resource)),
        );
        let mut kinds = self.kinds.lock().expect("the kinds lock");
        kinds.retain(|name, kind| wanted.get(name) == Some(&kind.resource));
        for (name, resource) in wanted {
            if kinds.contains_key(&name) {
                continue;
            }
            let writer = reflector::store::Writer::new(resource.clone());
            let store = writer.as_reader();
            let api = Api::<DynamicObject>::all_with(client.clone(), &resource);
            let events = reflector::reflector(
                writer,
                watcher(api, watcher::Config::default()).default_backoff(),
            );
            let this = self.clone();
            let task = tokio::spawn(async move {
                this.follow(events, Cache::note_namespaces).await;
            });
            tracing::debug!(kind = %name, "following a generated kind");
            kinds.insert(
                name,
                Kind {
                    resource,
                    store,
                    task,
                },
            );
        }
    }
}

impl Cache {
    /// Follows the metadata of the kinds accepted templates observe, each
    /// once the cluster serves it, and stops following the others.
    fn sync_observed(&self, client: &Client) {
        let templates = self.templates.state();
        let wanted = observed_kinds(templates.iter().filter(|t| accepted(t)));
        let mut observed = self.observed.lock().expect("the observed kinds lock");
        self.follow_kinds(
            client,
            &mut observed,
            wanted,
            |m| m.metadata.managed_fields = None,
            "an observed kind",
        );
    }

    /// Follows the metadata and status of the custom kinds accepted
    /// templates render, each once the cluster serves it, but those the
    /// cache follows otherwise, and stops following the others.
    fn sync_rendered(&self, client: &Client) {
        let templates: Vec<_> = self
            .templates
            .state()
            .into_iter()
            .filter(|t| accepted(t))
            .collect();
        let observed = observed_kinds(&templates);
        let held = |group: &str, kind: &str| {
            KINDS.iter().any(|s| s.group == group && s.kind == kind)
                || WALKED.iter().any(|w| w.0 == group && w.2 == kind)
                || (CERTIFICATE.0 == group && CERTIFICATE.2 == kind)
                || observed.contains(&(group.to_owned(), kind.to_owned()))
                || templates
                    .iter()
                    .any(|t| t.spec.crd.group == group && t.spec.crd.kind == kind)
        };
        let wanted: HashSet<(String, String)> = templates
            .iter()
            .flat_map(|t| {
                t.spec
                    .rendered_kinds()
                    .into_iter()
                    .filter(|(g, k)| !held(g, k))
                    .map(|(g, k)| (g.to_owned(), k.to_owned()))
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut rendered = self.rendered.lock().expect("the rendered kinds lock");
        self.follow_kinds(
            client,
            &mut rendered,
            wanted,
            workloads::status_only,
            "a rendered kind",
        );
    }

    /// Follows each kind of `wanted` in `followed`, once the cluster serves
    /// it, each object trimmed by `trim`, and stops following the others.
    fn follow_kinds<K>(
        &self,
        client: &Client,
        followed: &mut HashMap<GroupKind, Followed<K>>,
        wanted: HashSet<GroupKind>,
        trim: fn(&mut K),
        what: &str,
    ) where
        K: kube::Resource<DynamicType = ApiResource>
            + Clone
            + serde::de::DeserializeOwned
            + std::fmt::Debug
            + Send
            + Sync
            + 'static,
    {
        let before = followed.len();
        followed.retain(|kind, _| wanted.contains(kind));
        if followed.len() != before {
            self.changes.send_modify(|n| *n += 1);
        }
        for (group, kind) in wanted {
            if followed.contains_key(&(group.clone(), kind.clone())) {
                continue;
            }
            let store = Arc::new(OnceLock::new());
            let this = self.clone();
            let client = client.clone();
            let found = store.clone();
            let (g, k) = (group.clone(), kind.clone());
            let crds_changed = self.crds_changed.clone();
            let task = tokio::spawn(async move {
                let resource = served(&client, &g, &k, &crds_changed).await;
                let writer = reflector::store::Writer::new(resource.clone());
                let _ = found.set((resource.clone(), writer.as_reader()));
                let events = reflector::reflector(
                    writer,
                    watcher(
                        Api::<K>::all_with(client, &resource),
                        watcher::Config::default(),
                    )
                    .default_backoff()
                    .modify(trim),
                );
                this.follow_workloads(events).await;
            });
            tracing::debug!(%group, %kind, "following {what}");
            followed.insert((group, kind), Followed { store, task });
        }
    }
}

/// The kinds `templates` observe.
fn observed_kinds<'a>(
    templates: impl IntoIterator<Item = &'a Arc<ResourceTemplate>>,
) -> HashSet<GroupKind> {
    templates
        .into_iter()
        .flat_map(|t| t.spec.observed_kinds())
        .map(|(group, kind)| (group.to_owned(), kind.to_owned()))
        .collect()
}

/// Where the cluster serves `kind` of `group`, once it does: until then it
/// looks again, less and less often, and soon after a CRD comes or goes.
async fn served(client: &Client, group: &str, kind: &str, crds_changed: &Notify) -> ApiResource {
    let mut wait = LOOK_AGAIN.0;
    loop {
        let changed = crds_changed.notified();
        let mut changed = std::pin::pin!(changed);
        changed.as_mut().enable();
        match kube::discovery::group(client, group).await {
            Ok(found) => {
                if let Some((resource, _)) = found.recommended_kind(kind) {
                    return resource;
                }
                tracing::debug!(%group, %kind, "an observed kind is not served");
            }
            Err(error) => tracing::debug!(%group, %kind, %error, "an observed kind is not served"),
        }
        tokio::select! {
            () = changed => wait = LOOK_AGAIN.0,
            () = tokio::time::sleep(wait) => wait = (wait * 2).min(LOOK_AGAIN.1),
        }
    }
}

impl crate::instances::Related for Cache {
    fn crds_of(&self, kind: &str) -> Vec<String> {
        let followed = self.kinds();
        let mut generating: Vec<(bool, String)> = self
            .templates
            .state()
            .iter()
            .filter(|t| t.spec.crd.kind == kind)
            .map(|t| (t.spec.provides.is_empty(), t.spec.crd.crd_name()))
            .filter(|(_, crd)| followed.contains(crd))
            .collect();
        generating.sort();
        generating.into_iter().map(|(_, crd)| crd).collect()
    }

    fn grants(&self, namespace: &str) -> Vec<Arc<ResourceGrant>> {
        let mut all: Vec<_> = self
            .grants
            .state()
            .into_iter()
            .filter(|g| g.namespace().as_deref() == Some(namespace))
            .collect();
        all.sort_by_key(|g| g.name_any());
        all
    }

    fn claims(&self, namespace: &str) -> Vec<Arc<ResourceClaim>> {
        let mut all: Vec<_> = self
            .claims
            .state()
            .into_iter()
            .filter(|c| c.namespace().as_deref() == Some(namespace))
            .collect();
        all.sort_by_key(|c| c.name_any());
        all
    }

    fn reclaim_policy(&self, volume: &str) -> Option<String> {
        self.volumes
            .get(&ObjectRef::new(volume))
            .and_then(|v| v.spec.as_ref()?.persistent_volume_reclaim_policy.clone())
    }

    fn namespace_labels(&self) -> BTreeMap<String, BTreeMap<String, String>> {
        self.namespaces
            .state()
            .iter()
            .map(|n| (n.name_any(), n.labels().clone()))
            .collect()
    }

    fn nodes(&self, namespace: &str) -> Vec<Node> {
        let here = |o: &Arc<DynamicObject>| o.namespace().as_deref() == Some(namespace);
        let mut nodes: Vec<Node> = KINDS
            .iter()
            .zip(self.workloads.iter())
            .flat_map(|(shape, store)| {
                store
                    .state()
                    .into_iter()
                    .filter(here)
                    .map(move |object| Node::shaped(shape, object))
            })
            .collect();
        let observed: Vec<(ApiResource, Store<PartialObjectMeta<DynamicObject>>)> = {
            let observed = self.observed.lock().expect("the observed kinds lock");
            observed.values().filter_map(Followed::store).collect()
        };
        let metadata = WALKED
            .iter()
            .map(|&kind| workloads::walked_resource(kind))
            .zip(self.walked.iter().cloned())
            .chain(observed);
        for (resource, store) in metadata {
            nodes.extend(
                store
                    .state()
                    .into_iter()
                    .filter(|m| m.namespace().as_deref() == Some(namespace))
                    .map(|m| {
                        let object = Arc::new(DynamicObject {
                            types: None,
                            metadata: m.metadata.clone(),
                            data: serde_json::Value::Null,
                        });
                        Node::passed(&resource, object)
                    }),
            );
        }
        let rendered: Vec<(ApiResource, Store<DynamicObject>)> = {
            let rendered = self.rendered.lock().expect("the rendered kinds lock");
            rendered.values().filter_map(Followed::store).collect()
        };
        for (resource, store) in rendered {
            nodes.extend(
                store
                    .state()
                    .into_iter()
                    .filter(here)
                    .map(|object| Node::passed(&resource, object)),
            );
        }
        nodes
    }

    fn rendered_plural(&self, group: &str, kind: &str) -> Option<String> {
        let rendered = self.rendered.lock().expect("the rendered kinds lock");
        let (resource, store) = rendered
            .get(&(group.to_owned(), kind.to_owned()))?
            .store()?;
        store
            .wait_until_ready()
            .now_or_never()
            .is_some_and(|r| r.is_ok())
            .then_some(resource.plural)
    }

    fn events(&self, namespace: &str) -> Vec<Arc<Event>> {
        self.events
            .state()
            .into_iter()
            .filter(|e| e.metadata.namespace.as_deref() == Some(namespace))
            .collect()
    }

    fn instance(&self, crd_name: &str, namespace: &str, name: &str) -> Option<Arc<DynamicObject>> {
        let kinds = self.kinds.lock().expect("the kinds lock");
        let kind = kinds.get(crd_name)?;
        kind.store
            .get(&ObjectRef::new_with(name, kind.resource.clone()).within(namespace))
    }

    fn certificates(&self, namespace: &str) -> Option<Vec<Arc<DynamicObject>>> {
        self.certificates_served().then(|| {
            self.certificates
                .state()
                .into_iter()
                .filter(|c| c.namespace().as_deref() == Some(namespace))
                .collect()
        })
    }
}

/// The kind a generated CRD serves, from its name, `<plural>.<group>`, and
/// the kind and version it was generated with.
fn generated_kind(meta: &PartialObjectMeta<CustomResourceDefinition>) -> Option<ApiResource> {
    let name = meta.name_any();
    let (plural, group) = name.split_once('.')?;
    let from: serde_json::Value =
        serde_json::from_str(meta.annotations().get(GENERATED_FROM)?).ok()?;
    let gvk = GroupVersionKind::gvk(group, from["version"].as_str()?, from["kind"].as_str()?);
    Some(ApiResource::from_gvk_with_plural(&gvk, plural))
}

/// Whether the template is accepted, so its kind exists.
pub fn accepted(template: &ResourceTemplate) -> bool {
    template.status.as_ref().is_some_and(|s| {
        s.conditions
            .iter()
            .any(|c| c.type_ == ACCEPTED && c.status == "True")
    })
}
