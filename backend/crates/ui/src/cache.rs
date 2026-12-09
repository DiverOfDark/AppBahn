//! The shared cache: one set of informers, filled with the UI's own
//! read-only credentials, over the namespaces, the templates, the metadata of
//! the CRDs they generated and the instances of every generated kind, also
//! of a kind whose template is gone. Every person's reads come from here,
//! filtered by their access reviews, so the API server's load does not grow
//! with the number of people signed in. Secrets are never watched.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use appbahn_api::{
    ACCEPTED, GENERATED_FROM, MANAGED_BY, MANAGER, ResourceTemplate, TEMPLATE_LABEL,
};
use futures::{Stream, StreamExt};
use k8s_openapi::api::core::v1::Namespace;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::api::{ApiResource, DynamicObject, GroupVersionKind};
use kube::core::PartialObjectMeta;
use kube::runtime::reflector::{self, Store};
use kube::runtime::{WatchStreamExt, watcher};
use kube::{Api, Client, ResourceExt};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// The cache, cheap to clone.
#[derive(Clone)]
pub struct Cache {
    templates: Store<ResourceTemplate>,
    namespaces: Store<Namespace>,
    generated: Store<PartialObjectMeta<CustomResourceDefinition>>,
    kinds: Arc<Mutex<HashMap<String, Kind>>>,
    changes: watch::Sender<u64>,
}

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

impl Cache {
    /// Starts the informers with `client`, the UI's own credentials.
    pub fn start(client: Client) -> Cache {
        let (store, writer) = reflector::store();
        let (namespaces, namespace_writer) = reflector::store();
        let (generated, generated_writer) = reflector::store();
        let (changes, _) = watch::channel(0);
        let cache = Cache {
            templates: store,
            namespaces,
            generated,
            kinds: Arc::new(Mutex::new(HashMap::new())),
            changes,
        };
        let namespace_events = reflector::reflector(
            namespace_writer,
            watcher(
                Api::<Namespace>::all(client.clone()),
                watcher::Config::default(),
            )
            .default_backoff(),
        );
        let this = cache.clone();
        tokio::spawn(async move { this.follow(namespace_events, |_| {}).await });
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
            this.follow(events, |cache| cache.sync_kinds(&client)).await;
        });
        cache
    }

    /// Drives an informer's events, calling `then` and announcing a change
    /// after each one.
    async fn follow<K>(
        &self,
        events: impl Stream<Item = Result<watcher::Event<K>, watcher::Error>>,
        then: impl Fn(&Cache),
    ) {
        let mut events = std::pin::pin!(events);
        while let Some(event) = events.next().await {
            match event {
                Ok(watcher::Event::InitApply(_)) => {}
                Ok(_) => {
                    then(self);
                    self.changes.send_modify(|n| *n += 1);
                }
                Err(e) => tracing::warn!(error = %e, "an informer's watch failed; retrying"),
            }
        }
    }

    /// Waits until the templates' first list is in.
    pub async fn ready(&self) {
        let _ = self.templates.wait_until_ready().await;
    }

    /// Every template.
    pub fn templates(&self) -> Vec<Arc<ResourceTemplate>> {
        let mut all = self.templates.state();
        all.sort_by_key(|t| t.name_any());
        all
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
            .map(|t| {
                let crd = &t.spec.crd;
                let gvk = GroupVersionKind::gvk(&crd.group, &crd.version, &crd.kind);
                (
                    crd.crd_name(),
                    ApiResource::from_gvk_with_plural(&gvk, &crd.plural),
                )
            })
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
            let task = tokio::spawn(async move { this.follow(events, |_| {}).await });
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
fn accepted(template: &ResourceTemplate) -> bool {
    template.status.as_ref().is_some_and(|s| {
        s.conditions
            .iter()
            .any(|c| c.type_ == ACCEPTED && c.status == "True")
    })
}
