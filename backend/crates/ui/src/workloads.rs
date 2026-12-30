//! The workloads an instance rendered, and those the objects it rendered
//! created, read live from the shared cache: for each object of a common
//! Kubernetes kind, its health and the few facts that say what it runs and
//! where it answers. Each kind is one entry of [`KINDS`]: where the cache
//! finds it and how to read it, so a kind is added in one place.
//!
//! An operator creates objects of its own for a custom resource an instance
//! rendered, such as the pods, claims and Services of a database cluster,
//! and owns them. The walk follows owner references down from every
//! rendered object, of any kind, and shows what it finds of the common
//! kinds, each marked with the object that owns it; objects of other kinds
//! are walked through and not shown. The claims it finds show in the
//! Volumes section ([`crate::volumes`]), not as cards. The walk passes through the kinds the
//! cache holds: those it shows, the ReplicaSets between a Deployment and its
//! pods, and the kinds templates observe, such as Strimzi's `StrimziPodSet`
//! between a `Kafka` and its pods, of which the cache holds the metadata
//! alone. A rendered object of a kind the cache does not hold is known by
//! its group, kind and name, which its dependents' owner references name;
//! below it, the walk goes by uid.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use appbahn_api::RenderedObject;
use k8s_openapi::api::core::v1::Event;
use kube::ResourceExt;
use kube::api::{ApiResource, DynamicObject, GroupVersionKind};
use serde::Serialize;
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::access::Question;

/// One object of a common kind but a claim, or the pods one object owns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Workload {
    /// Its kind, such as `Deployment`; `Pods` for the pods of one owner.
    pub kind: String,
    /// Its name; for pods, their owner's.
    pub name: String,
    /// The object that owns it, for one the instance did not render itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<Owner>,
    /// Its health; null for a kind that has none, such as an Ingress.
    #[schema(required)]
    pub health: Option<Health>,
    /// What it says about itself, in order.
    pub facts: Vec<Fact>,
}

/// The object that owns a workload, as its owner reference names it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Owner {
    /// Its kind, such as `Cluster`.
    pub kind: String,
    pub name: String,
}

/// How a workload is doing, in the resource tree's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum Health {
    /// It does what it was asked: every pod ready, a claim bound.
    Healthy,
    /// It is getting there: a rollout under way, a claim not bound yet.
    Progressing,
    /// A rollout that is over left pods not ready, or it failed.
    Degraded,
    /// The instance rendered it, and it is not in the cluster.
    Missing,
}

/// One thing a workload says, such as its image or its URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    /// What it is, such as `Image` or `URL`.
    pub label: String,
    pub value: String,
    /// Which part of the workload it is about, such as a container's name
    /// when it has several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Where it links, for a URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// The state that goes with it, such as a host's certificate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<FactState>,
}

/// The state of something a fact names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FactState {
    pub health: Health,
    /// It in words, such as `Certificate issued`.
    pub text: String,
    /// Why, when it says.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
}

/// What reading a workload may look at besides the object itself.
#[derive(Default)]
pub struct Around {
    /// cert-manager's Certificates the instance rendered or its Ingresses
    /// own; none when cert-manager is not installed or the person may not
    /// list them.
    pub certificates: Option<Vec<Arc<DynamicObject>>>,
    /// Why Kubernetes last refused to create a pod, by the kind and name of
    /// the workload that asked, from the namespace's `FailedCreate` events;
    /// empty when the person may not list events.
    pub refused_pods: BTreeMap<(String, String), String>,
}

/// The label of the fact that says a workload cannot create its pods.
pub const CANNOT_CREATE_PODS: &str = "Cannot create pods";

/// Why Kubernetes last refused to create a pod, by the kind and name of the
/// workload that asked, among `events`.
pub fn refused_pods(events: &[Arc<Event>]) -> BTreeMap<(String, String), String> {
    let when = |e: &Event| {
        e.last_timestamp
            .as_ref()
            .map(|t| t.0)
            .or_else(|| e.event_time.as_ref().map(|t| t.0))
            .or_else(|| e.metadata.creation_timestamp.as_ref().map(|t| t.0))
    };
    let mut failed: Vec<&Event> = events
        .iter()
        .map(AsRef::as_ref)
        .filter(|e| e.reason.as_deref() == Some("FailedCreate"))
        .collect();
    failed.sort_by_key(|e| when(e));
    failed
        .into_iter()
        .filter_map(|e| {
            let o = &e.involved_object;
            Some((
                (o.kind.clone()?, o.name.clone()?),
                e.message.clone().unwrap_or_default(),
            ))
        })
        .collect()
}

/// What reading a workload gives: its health, when its kind has one, and
/// its facts.
type Reading = (Option<Health>, Vec<Fact>);

/// A kind of workload: where the cache finds it and how it reads.
pub struct Shape {
    pub group: &'static str,
    pub version: &'static str,
    pub kind: &'static str,
    pub plural: &'static str,
    /// How its card reads; none for a kind that gets no card, such as a
    /// claim, which the Volumes section shows.
    read: Option<fn(&Value, &Around) -> Reading>,
    /// The kinds of the objects it creates and already sums up, such as a
    /// Deployment's pods: those below it get no card of their own.
    covers: &'static [&'static str],
}

/// The kinds the walk shows: each gets a card, but claims, which show
/// among the instance's volumes.
pub static KINDS: &[Shape] = &[
    Shape {
        group: "apps",
        version: "v1",
        kind: "Deployment",
        plural: "deployments",
        read: Some(deployment),
        covers: &["Pod"],
    },
    Shape {
        group: "apps",
        version: "v1",
        kind: "StatefulSet",
        plural: "statefulsets",
        read: Some(stateful_set),
        covers: &["Pod"],
    },
    Shape {
        group: "apps",
        version: "v1",
        kind: "DaemonSet",
        plural: "daemonsets",
        read: Some(daemon_set),
        covers: &["Pod"],
    },
    Shape {
        group: "batch",
        version: "v1",
        kind: "Job",
        plural: "jobs",
        read: Some(job),
        covers: &["Pod"],
    },
    Shape {
        group: "batch",
        version: "v1",
        kind: "CronJob",
        plural: "cronjobs",
        read: Some(cron_job),
        covers: &["Job", "Pod"],
    },
    Shape {
        group: "networking.k8s.io",
        version: "v1",
        kind: "Ingress",
        plural: "ingresses",
        read: Some(ingress),
        covers: &[],
    },
    Shape {
        group: "",
        version: "v1",
        kind: "Service",
        plural: "services",
        read: Some(service),
        covers: &[],
    },
    Shape {
        group: "",
        version: "v1",
        kind: "PersistentVolumeClaim",
        plural: "persistentvolumeclaims",
        read: None,
        covers: &[],
    },
    Shape {
        group: "",
        version: "v1",
        kind: "Pod",
        plural: "pods",
        read: Some(pod),
        covers: &[],
    },
];

/// The kind whose objects the cards sum up by owner.
const POD: &str = "Pod";

/// The kind the Volumes section shows instead of cards.
const CLAIM: &str = "PersistentVolumeClaim";

/// The kinds the walk passes through without showing them, such as the
/// ReplicaSets between a Deployment and its pods: the cache holds only
/// their metadata. Group, version, kind and plural.
pub static WALKED: &[(&str, &str, &str, &str)] = &[("apps", "v1", "ReplicaSet", "replicasets")];

/// How deep the walk goes below a rendered object.
pub const DEPTH: usize = 8;

/// cert-manager's Certificate, which an Ingress's annotation asks for.
pub const CERTIFICATE: (&str, &str, &str, &str) =
    ("cert-manager.io", "v1", "Certificate", "certificates");

impl Shape {
    /// The shape of a rendered object, when it is a workload.
    pub fn of(object: &RenderedObject) -> Option<&'static Shape> {
        KINDS
            .iter()
            .find(|s| s.group == object.group() && s.kind == object.kind)
    }

    /// Where the API serves it.
    pub fn resource(&self) -> ApiResource {
        walked_resource((self.group, self.version, self.kind, self.plural))
    }

    /// The question that decides whether a person sees it in a namespace.
    pub fn question(&self, namespace: &str) -> Question {
        Question::object("list", self.group, self.plural, namespace, "")
    }

    /// The workload `object`, or a missing one when the cluster has none.
    pub fn read(&self, name: &str, object: Option<&DynamicObject>, around: &Around) -> Workload {
        let (health, facts) = match (object, self.read) {
            (Some(o), Some(read)) => read(&serde_json::to_value(o).unwrap_or_default(), around),
            (Some(_), None) => (None, Vec::new()),
            (None, _) => (Some(Health::Missing), Vec::new()),
        };
        Workload {
            kind: self.kind.to_owned(),
            name: name.to_owned(),
            via: None,
            health,
            facts,
        }
    }
}

/// Where the API serves a kind, given as `(group, version, kind, plural)`.
pub fn walked_resource((group, version, kind, plural): (&str, &str, &str, &str)) -> ApiResource {
    ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk(group, version, kind), plural)
}

/// The question that decides whether a person sees the claims in a
/// namespace, which the Volumes section shows.
pub fn claim_question(namespace: &str) -> Question {
    KINDS
        .iter()
        .find(|s| s.kind == CLAIM)
        .expect("the claims' shape")
        .question(namespace)
}

/// The question that decides whether a person sees the pods in a
/// namespace, and so why their containers do not run.
pub fn pod_question(namespace: &str) -> Question {
    KINDS
        .iter()
        .find(|s| s.kind == POD)
        .expect("the pods' shape")
        .question(namespace)
}

/// The question that decides whether a person sees the Certificates in a
/// namespace.
pub fn certificate_question(namespace: &str) -> Question {
    Question::object("list", CERTIFICATE.0, CERTIFICATE.3, namespace, "")
}

/// The Certificates among `all` that belong to an instance that rendered
/// `objects` and shows the Ingresses `ingresses`: those it rendered itself,
/// first, then those its Ingresses own, such as one cert-manager made from
/// an Ingress's annotation before the instance rendered its own for the
/// same host.
pub fn certificates_of(
    all: Vec<Arc<DynamicObject>>,
    objects: &[RenderedObject],
    ingresses: &[&str],
) -> Vec<Arc<DynamicObject>> {
    let rendered = |c: &DynamicObject| {
        let name = c.name_any();
        objects
            .iter()
            .any(|o| o.group() == CERTIFICATE.0 && o.kind == CERTIFICATE.2 && o.name == name)
    };
    let (mut ours, owned): (Vec<_>, Vec<_>) = all
        .into_iter()
        .filter(|c| {
            rendered(c)
                || c.owner_references()
                    .iter()
                    .any(|o| o.kind == "Ingress" && ingresses.contains(&o.name.as_str()))
        })
        .partition(|c| rendered(c));
    ours.extend(owned);
    ours
}

/// An object in an instance's namespace that the walk may reach: one of a
/// common kind, or of a kind it only passes through, of which the cache
/// holds the metadata alone.
#[derive(Clone)]
pub struct Node {
    /// Its shape; none for a kind the walk only passes through.
    pub shape: Option<&'static Shape>,
    /// Its kind, such as `ReplicaSet`.
    pub kind: String,
    /// Its API group, empty for the core group.
    pub group: String,
    /// Its kind's plural, such as `replicasets`.
    pub plural: String,
    pub object: Arc<DynamicObject>,
}

impl Node {
    /// An object of a common kind.
    pub fn shaped(shape: &'static Shape, object: Arc<DynamicObject>) -> Node {
        Node {
            shape: Some(shape),
            kind: shape.kind.to_owned(),
            group: shape.group.to_owned(),
            plural: shape.plural.to_owned(),
            object,
        }
    }

    /// An object of a kind the walk only passes through, served as
    /// `resource`: its metadata alone, or its metadata and status, for a
    /// kind a template renders.
    pub fn passed(resource: &ApiResource, object: Arc<DynamicObject>) -> Node {
        Node {
            shape: None,
            kind: resource.kind.clone(),
            group: resource.group.clone(),
            plural: resource.plural.clone(),
            object,
        }
    }

    /// The question that decides whether a person sees it.
    pub fn question(&self, namespace: &str) -> Question {
        Question::object("list", &self.group, &self.plural, namespace, "")
    }

    /// Whether the cache holds only its metadata, as of a kind the walk
    /// passes through, such as a ReplicaSet.
    pub fn metadata_only(&self) -> bool {
        self.shape.is_none() && self.object.data.get("status").is_none()
    }
}

/// The objects of a namespace the walk may reach, by what owns them.
pub struct Tree {
    nodes: Vec<Node>,
    /// The nodes each uid owns.
    by_owner: HashMap<String, Vec<usize>>,
    /// The nodes each owner owns, by its group, kind and name.
    by_owner_name: HashMap<(String, String, String), Vec<usize>>,
}

/// The group of an `apiVersion`, empty for the core group.
fn group_of(api_version: &str) -> &str {
    api_version.split_once('/').map_or("", |(group, _)| group)
}

impl Tree {
    /// The tree of `nodes`, all in one namespace.
    pub fn new(mut nodes: Vec<Node>) -> Tree {
        // Siblings in the order of the kinds, then by name.
        let order = |n: &Node| {
            n.shape
                .and_then(|s| KINDS.iter().position(|k| std::ptr::eq(k, s)))
                .unwrap_or(KINDS.len())
        };
        nodes.sort_by(|a, b| {
            (order(a), &a.kind, a.object.name_any()).cmp(&(order(b), &b.kind, b.object.name_any()))
        });
        let mut by_owner: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_owner_name: HashMap<(String, String, String), Vec<usize>> = HashMap::new();
        for (at, node) in nodes.iter().enumerate() {
            for owner in node.object.owner_references() {
                by_owner.entry(owner.uid.clone()).or_default().push(at);
                by_owner_name
                    .entry((
                        group_of(&owner.api_version).to_owned(),
                        owner.kind.clone(),
                        owner.name.clone(),
                    ))
                    .or_default()
                    .push(at);
            }
        }
        Tree {
            nodes,
            by_owner,
            by_owner_name,
        }
    }

    /// The object of `shape` called `name`.
    fn find(&self, shape: &Shape, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| {
            n.shape.is_some_and(|s| std::ptr::eq(s, shape)) && n.object.name_any() == name
        })
    }

    /// Where the object the instance rendered as `object` is among the
    /// nodes, when the cache holds it.
    pub fn rendered(&self, object: &RenderedObject) -> Option<usize> {
        self.nodes.iter().position(|n| {
            n.group == object.group() && n.kind == object.kind && n.object.name_any() == object.name
        })
    }

    /// The node at `at`.
    pub fn node(&self, at: usize) -> &Node {
        &self.nodes[at]
    }

    /// What the node at `at` owns: by owner reference, and a StatefulSet's
    /// claims by name.
    pub fn children(&self, at: usize) -> Vec<usize> {
        let node = &self.nodes[at];
        let uid = node.object.uid().unwrap_or_default();
        let mut children = self.by_owner.get(&uid).cloned().unwrap_or_default();
        if node.shape.is_some_and(|s| s.kind == "StatefulSet") {
            children.extend(self.claims_of_set(&node.object));
        }
        children
    }

    /// What the object the instance rendered as `object` owns, known by its
    /// group, kind and name, for one the cache does not hold.
    pub fn children_by_name(&self, object: &RenderedObject) -> Vec<usize> {
        let key = (
            object.group().to_owned(),
            object.kind.clone(),
            object.name.clone(),
        );
        self.by_owner_name.get(&key).cloned().unwrap_or_default()
    }

    /// The claims a StatefulSet's claim templates made, named
    /// `<template>-<set>-<ordinal>`, which no owner reference ties to it
    /// unless its retention policy deletes them.
    fn claims_of_set(&self, set: &DynamicObject) -> Vec<usize> {
        let prefixes: Vec<String> = set.data["spec"]["volumeClaimTemplates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["metadata"]["name"].as_str())
            .map(|t| format!("{t}-{}-", set.name_any()))
            .collect();
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.shape.is_some_and(|s| s.kind == CLAIM))
            .filter(|(_, n)| {
                let name = n.object.name_any();
                prefixes.iter().any(|p| {
                    name.strip_prefix(p.as_str()).is_some_and(|ordinal| {
                        !ordinal.is_empty() && ordinal.bytes().all(|b| b.is_ascii_digit())
                    })
                })
            })
            .map(|(at, _)| at)
            .collect()
    }
}

/// What the walk found for one card: an object of a common kind, or the
/// pods one object owns that no workload above them sums up.
pub enum Found<'a> {
    One {
        shape: &'static Shape,
        name: String,
        /// The object; none when the instance rendered it and the cluster
        /// does not hold it.
        object: Option<&'a DynamicObject>,
        via: Option<Owner>,
    },
    Pods {
        owner: Owner,
        pods: Vec<&'a DynamicObject>,
    },
}

impl Found<'_> {
    /// The shape whose permission decides whether a person sees it.
    pub fn shape(&self) -> &'static Shape {
        match self {
            Found::One { shape, .. } => shape,
            Found::Pods { .. } => KINDS
                .iter()
                .find(|s| s.kind == POD)
                .expect("the pods' shape"),
        }
    }

    /// The claim it is, when it is one: its name, the object when the
    /// cluster holds it, and the object that owns it when the instance did
    /// not render it.
    pub fn claim(&self) -> Option<(&str, Option<&DynamicObject>, Option<&Owner>)> {
        match self {
            Found::One {
                shape,
                name,
                object,
                via,
            } if shape.kind == CLAIM => Some((name, *object, via.as_ref())),
            _ => None,
        }
    }

    /// Its Ingress's name, when it is one.
    pub fn ingress(&self) -> Option<&str> {
        match self {
            Found::One { shape, name, .. } if shape.kind == "Ingress" => Some(name),
            _ => None,
        }
    }

    /// Its card.
    pub fn read(&self, around: &Around) -> Workload {
        match self {
            Found::One {
                shape,
                name,
                object,
                via,
            } => Workload {
                via: via.clone(),
                ..shape.read(name, *object, around)
            },
            Found::Pods { owner, pods } => {
                let values: Vec<Value> = pods
                    .iter()
                    .map(|p| serde_json::to_value(p).unwrap_or_default())
                    .collect();
                let (health, facts) = read_pods(&values.iter().collect::<Vec<_>>());
                Workload {
                    kind: "Pods".to_owned(),
                    name: owner.name.clone(),
                    via: Some(owner.clone()),
                    health,
                    facts,
                }
            }
        }
    }
}

/// The cards of an instance that rendered `objects`, in `tree`, its
/// namespace: each rendered object of a common kind, followed by what it
/// and the rendered objects of other kinds own, down the owner references.
/// A workload's own pods, and a CronJob's Jobs, get no card; the other pods
/// get one card for each owner.
pub fn walk<'a>(objects: &[RenderedObject], tree: &'a Tree) -> Vec<Found<'a>> {
    walked(objects, tree).found
}

/// Every pod the walk from `objects` reaches in `tree`, those a workload
/// sums up included, in the order it reaches them: what says why its
/// containers do not run.
pub fn pods<'a>(objects: &[RenderedObject], tree: &'a Tree) -> Vec<&'a DynamicObject> {
    walked(objects, tree).reached
}

fn walked<'a>(objects: &[RenderedObject], tree: &'a Tree) -> Walk<'a> {
    let mut walk = Walk {
        tree,
        seen: HashSet::new(),
        found: Vec::new(),
        pods: HashMap::new(),
        reached: Vec::new(),
    };
    // A rendered object is shown as rendered, not as another's.
    for object in objects {
        if let Some(node) = Shape::of(object).and_then(|s| tree.find(s, &object.name)) {
            walk.seen.insert(node.object.uid().unwrap_or_default());
        }
    }
    for object in objects {
        let owner = Owner {
            kind: object.kind.clone(),
            name: object.name.clone(),
        };
        match Shape::of(object) {
            Some(shape) => {
                let node = tree.find(shape, &object.name);
                if shape.kind == POD
                    && let Some(node) = node
                {
                    walk.reached.push(node.object.as_ref());
                }
                walk.found.push(Found::One {
                    shape,
                    name: object.name.clone(),
                    object: node.map(|n| n.object.as_ref()),
                    via: None,
                });
                if let Some(node) = node {
                    walk.below(node, &owner, shape.covers.to_vec(), 1);
                }
            }
            None => {
                let key = (
                    object.group().to_owned(),
                    object.kind.clone(),
                    object.name.clone(),
                );
                let key_text = format!("{}/{}/{}", key.0, key.1, key.2);
                for &at in tree.by_owner_name.get(&key).into_iter().flatten() {
                    walk.visit(at, &owner, &key_text, &[], 1);
                }
            }
        }
    }
    walk
}

/// A walk under way.
struct Walk<'a> {
    tree: &'a Tree,
    /// The uids already reached: an owner reference that loops comes back
    /// to one, and an object with several owners shows once.
    seen: HashSet<String>,
    found: Vec<Found<'a>>,
    /// Where the card of each owner's pods is among `found`.
    pods: HashMap<String, usize>,
    /// Every pod reached, shown or not.
    reached: Vec<&'a DynamicObject>,
}

impl<'a> Walk<'a> {
    /// Visits what `node` owns.
    fn below(&mut self, node: &'a Node, owner: &Owner, covered: Vec<&'static str>, depth: usize) {
        let uid = node.object.uid().unwrap_or_default();
        let mut children: Vec<usize> = self.tree.by_owner.get(&uid).cloned().unwrap_or_default();
        if node.shape.is_some_and(|s| s.kind == "StatefulSet") {
            children.extend(self.tree.claims_of_set(&node.object));
        }
        for at in children {
            self.visit(at, owner, &uid, &covered, depth);
        }
    }

    /// Visits the node at `at`, which `owner`, known as `owner_key`, owns,
    /// below workloads that sum up the kinds `covered`.
    fn visit(
        &mut self,
        at: usize,
        owner: &Owner,
        owner_key: &str,
        covered: &[&'static str],
        depth: usize,
    ) {
        let tree = self.tree;
        let node = &tree.nodes[at];
        if depth > DEPTH || !self.seen.insert(node.object.uid().unwrap_or_default()) {
            return;
        }
        let mut below = covered.to_vec();
        if let Some(shape) = node.shape {
            if shape.kind == POD {
                self.reached.push(node.object.as_ref());
                if !covered.contains(&POD) {
                    match self.pods.get(owner_key) {
                        Some(&card) => {
                            if let Found::Pods { pods, .. } = &mut self.found[card] {
                                pods.push(node.object.as_ref());
                            }
                        }
                        None => {
                            self.pods.insert(owner_key.to_owned(), self.found.len());
                            self.found.push(Found::Pods {
                                owner: owner.clone(),
                                pods: vec![node.object.as_ref()],
                            });
                        }
                    }
                }
            } else if !covered.contains(&shape.kind) {
                self.found.push(Found::One {
                    shape,
                    name: node.object.name_any(),
                    object: Some(node.object.as_ref()),
                    via: Some(owner.clone()),
                });
            }
            below.extend(shape.covers);
        }
        let owner = Owner {
            kind: node.kind.clone(),
            name: node.object.name_any(),
        };
        self.below(node, &owner, below, depth + 1);
    }
}

/// Keeps of an object what reading it takes, so the cache holds less: no
/// managed fields or last applied configuration, and of a pod template only
/// each container's name and image, and each init container's name.
pub fn trim(object: &mut DynamicObject) {
    object.metadata.managed_fields = None;
    if let Some(annotations) = object.metadata.annotations.as_mut() {
        annotations.remove("kubectl.kubernetes.io/last-applied-configuration");
    }
    let spec = &mut object.data["spec"];
    let pods = if spec.get("containers").is_some() {
        Some(spec)
    } else if spec.get("template").is_some() {
        Some(&mut spec["template"]["spec"])
    } else if spec.get("jobTemplate").is_some() {
        Some(&mut spec["jobTemplate"]["spec"]["template"]["spec"])
    } else {
        None
    };
    if let Some(pods) = pods.filter(|p| p.is_object()) {
        let containers: Vec<Value> = pods["containers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| json!({"name": c["name"], "image": c["image"]}))
            .collect();
        let init: Vec<Value> = pods["initContainers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| json!({"name": c["name"]}))
            .collect();
        *pods = if init.is_empty() {
            json!({"containers": containers})
        } else {
            json!({"containers": containers, "initContainers": init})
        };
    }
}

/// Keeps of an object of a kind a template renders its metadata, but
/// managed fields and the last applied configuration, and its status: what
/// its health reads.
pub fn status_only(object: &mut DynamicObject) {
    object.metadata.managed_fields = None;
    if let Some(annotations) = object.metadata.annotations.as_mut() {
        annotations.remove("kubectl.kubernetes.io/last-applied-configuration");
    }
    object.data = json!({"status": object.data["status"].take()});
}

fn fact(label: &str, value: impl Into<String>) -> Fact {
    Fact {
        label: label.to_owned(),
        value: value.into(),
        detail: None,
        href: None,
        state: None,
    }
}

pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn number(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default()
}

/// The condition `type_` of an object's status.
pub(crate) fn condition<'a>(object: &'a Value, type_: &str) -> Option<&'a Value> {
    object["status"]["conditions"]
        .as_array()?
        .iter()
        .find(|c| c["type"] == type_)
}

/// Whether the controller has seen the object's current spec.
fn observed(object: &Value) -> bool {
    match (
        object["metadata"]["generation"].as_i64(),
        object["status"]["observedGeneration"].as_i64(),
    ) {
        (Some(generation), Some(observed)) => observed >= generation,
        (Some(_), None) => false,
        _ => true,
    }
}

/// The image of each container of a pod template.
fn images(pod: &Value) -> Vec<Fact> {
    let containers = pod["spec"]["containers"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let several = containers.len() > 1;
    containers
        .iter()
        .map(|c| Fact {
            detail: several.then(|| text(&c["name"]).to_owned()),
            ..fact("Image", text(&c["image"]))
        })
        .collect()
}

fn ready_of(label: &str, ready: i64, desired: i64) -> Fact {
    fact(label, format!("{ready} of {desired} ready"))
}

/// A Deployment: progressing while it rolls out, degraded when its rollout
/// timed out, or finished with pods not ready.
fn deployment(d: &Value, _: &Around) -> Reading {
    let desired = d["spec"]["replicas"].as_i64().unwrap_or(1);
    let status = &d["status"];
    let ready = number(&status["readyReplicas"]);
    let updated = number(&status["updatedReplicas"]);
    let progress = condition(d, "Progressing").map_or("", |c| text(&c["reason"]));
    let health = if !observed(d) {
        Health::Progressing
    } else if progress == "ProgressDeadlineExceeded" {
        Health::Degraded
    } else if updated < desired || number(&status["replicas"]) > updated {
        Health::Progressing
    } else if ready < desired {
        // A rollout that is over says so; until then, pods are starting.
        if progress == "NewReplicaSetAvailable" {
            Health::Degraded
        } else {
            Health::Progressing
        }
    } else {
        Health::Healthy
    };
    let mut facts = images(&d["spec"]["template"]);
    facts.push(ready_of("Replicas", ready, desired));
    // Its ReplicaSet could not create a pod, such as one a quota refused.
    match condition(d, "ReplicaFailure").filter(|c| c["status"] == "True") {
        Some(c) => {
            facts.push(fact(CANNOT_CREATE_PODS, text(&c["message"])));
            (Some(Health::Degraded), facts)
        }
        None => (Some(health), facts),
    }
}

/// A StatefulSet: its status says no more than whether its pods are
/// updated and ready, so it is progressing until they are.
fn stateful_set(s: &Value, around: &Around) -> Reading {
    let desired = s["spec"]["replicas"].as_i64().unwrap_or(1);
    let ready = number(&s["status"]["readyReplicas"]);
    let health = if observed(s) && ready >= desired {
        Health::Healthy
    } else {
        Health::Progressing
    };
    let mut facts = images(&s["spec"]["template"]);
    facts.push(ready_of("Replicas", ready, desired));
    // Fewer pods than it wants, and Kubernetes refused to create one, such
    // as one a quota refused: its status has no condition that says so.
    let name = text(&s["metadata"]["name"]).to_owned();
    let refused = around
        .refused_pods
        .get(&("StatefulSet".to_owned(), name))
        .filter(|_| number(&s["status"]["replicas"]) < desired);
    match refused {
        Some(message) => {
            facts.push(fact(CANNOT_CREATE_PODS, message.clone()));
            (Some(Health::Degraded), facts)
        }
        None => (Some(health), facts),
    }
}

/// A DaemonSet: likewise, a pod on each node it schedules to.
fn daemon_set(s: &Value, _: &Around) -> Reading {
    let status = &s["status"];
    let desired = number(&status["desiredNumberScheduled"]);
    let ready = number(&status["numberReady"]);
    let health = if observed(s) && ready >= desired {
        Health::Healthy
    } else {
        Health::Progressing
    };
    let mut facts = images(&s["spec"]["template"]);
    facts.push(ready_of("Pods", ready, desired));
    (Some(health), facts)
}

/// A Job: healthy once complete, degraded when it failed.
fn job(j: &Value, _: &Around) -> Reading {
    let holds = |type_: &str| condition(j, type_).is_some_and(|c| c["status"] == "True");
    let (health, state) = if holds("Complete") {
        (Health::Healthy, "Complete")
    } else if holds("Failed") {
        (Health::Degraded, "Failed")
    } else {
        (Health::Progressing, "Running")
    };
    let mut facts = images(&j["spec"]["template"]);
    facts.push(fact("Last run", state));
    (Some(health), facts)
}

/// A CronJob: progressing while a run is active, degraded when its last
/// run did not succeed.
fn cron_job(c: &Value, _: &Around) -> Reading {
    let status = &c["status"];
    let scheduled = status["lastScheduleTime"].as_str();
    let succeeded = status["lastSuccessfulTime"].as_str();
    let active = status["active"].as_array().is_some_and(|a| !a.is_empty());
    // Both are RFC 3339 in UTC, so they sort as text.
    let (health, last) = match (active, scheduled, succeeded) {
        (true, _, _) => (Health::Progressing, "Running"),
        (false, None, _) => (Health::Healthy, "Not run yet"),
        (false, Some(s), Some(ok)) if ok >= s => (Health::Healthy, "Succeeded"),
        (false, Some(_), _) => (Health::Degraded, "Did not succeed"),
    };
    let mut facts = images(&c["spec"]["jobTemplate"]["spec"]["template"]);
    facts.push(fact("Schedule", text(&c["spec"]["schedule"])));
    if c["spec"]["suspend"] == true {
        facts.push(fact("Suspended", "yes"));
    }
    facts.push(fact("Last run", last));
    if let Some(s) = scheduled {
        facts.push(fact("Last scheduled", s));
    }
    (Some(health), facts)
}

/// An Ingress: a URL for each host, https when its TLS lists the host, with
/// the state of the host's certificate when cert-manager issues it.
fn ingress(i: &Value, around: &Around) -> Reading {
    let tls: Vec<&str> = i["spec"]["tls"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|t| t["hosts"].as_array().into_iter().flatten().map(text))
        .collect();
    let annotations = &i["metadata"]["annotations"];
    let issued = annotations.get("cert-manager.io/cluster-issuer").is_some()
        || annotations.get("cert-manager.io/issuer").is_some();
    let mut hosts: Vec<&str> = Vec::new();
    for rule in i["spec"]["rules"].as_array().into_iter().flatten() {
        let host = text(&rule["host"]);
        if !host.is_empty() && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    let facts = hosts
        .into_iter()
        .map(|host| {
            let secure = tls.contains(&host);
            let url = format!("{}://{host}", if secure { "https" } else { "http" });
            let state = around
                .certificates
                .as_ref()
                .filter(|_| secure)
                .and_then(|certificates| certificate(host, certificates, issued));
            Fact {
                href: Some(url.clone()),
                state,
                ..fact("URL", url)
            }
        })
        .collect();
    (None, facts)
}

/// The state of the certificate for `host` among `certificates`; none
/// yet, when cert-manager is asked for one.
fn certificate(host: &str, certificates: &[Arc<DynamicObject>], issued: bool) -> Option<FactState> {
    let found = certificates.iter().find(|c| {
        c.data["spec"]["dnsNames"]
            .as_array()
            .is_some_and(|names| names.iter().any(|n| n == host))
    });
    let Some(found) = found else {
        return issued.then(|| FactState {
            health: Health::Progressing,
            text: "No certificate yet".to_owned(),
            message: String::new(),
        });
    };
    let ready = condition(&found.data, "Ready");
    let field = |key: &str| ready.map_or("", |r| text(&r[key])).to_owned();
    Some(if field("status") == "True" {
        FactState {
            health: Health::Healthy,
            text: "Certificate issued".to_owned(),
            message: field("message"),
        }
    } else {
        let reason = field("reason");
        FactState {
            health: Health::Progressing,
            text: if reason.is_empty() {
                "Certificate not issued yet".to_owned()
            } else {
                format!("Certificate: {reason}")
            },
            message: field("message"),
        }
    })
}

/// A Service: its type and ports, and a LoadBalancer's external address,
/// which it is progressing without.
fn service(s: &Value, _: &Around) -> Reading {
    let type_ = s["spec"]["type"].as_str().unwrap_or("ClusterIP");
    let mut facts = vec![fact("Type", type_)];
    if type_ == "ExternalName" {
        facts.push(fact("External name", text(&s["spec"]["externalName"])));
        return (Some(Health::Healthy), facts);
    }
    let ports: Vec<String> = s["spec"]["ports"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let protocol = p["protocol"].as_str().unwrap_or("TCP");
            match p["nodePort"].as_i64() {
                Some(node) => format!("{}:{node}/{protocol}", number(&p["port"])),
                None => format!("{}/{protocol}", number(&p["port"])),
            }
        })
        .collect();
    if !ports.is_empty() {
        facts.push(fact("Ports", ports.join(", ")));
    }
    let mut health = Health::Healthy;
    if type_ == "LoadBalancer" {
        let addresses: Vec<&str> = s["status"]["loadBalancer"]["ingress"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| {
                a["ip"]
                    .as_str()
                    .or(a["hostname"].as_str())
                    .unwrap_or_default()
            })
            .filter(|a| !a.is_empty())
            .collect();
        if addresses.is_empty() {
            health = Health::Progressing;
            facts.push(fact("External address", "Pending"));
        } else {
            facts.push(fact("External address", addresses.join(", ")));
        }
    }
    (Some(health), facts)
}

/// Why a container cannot run, when it waits for one of these: a pod
/// that does so is degraded, not starting.
pub const STUCK: &[&str] = &[
    "CrashLoopBackOff",
    "ImagePullBackOff",
    "ErrImagePull",
    "InvalidImageName",
    "CreateContainerConfigError",
    "CreateContainerError",
    "RunContainerError",
];

/// A Pod, read as the pods of one owner are.
fn pod(p: &Value, _: &Around) -> Reading {
    read_pods(&[p])
}

/// The pods of one owner: healthy when all are ready, degraded when a
/// container cannot run or a pod failed, else progressing; with their
/// images, how many are ready and how often their containers restarted. A
/// pod that ran to completion counts for neither.
fn read_pods(pods: &[&Value]) -> Reading {
    let running: Vec<&Value> = pods
        .iter()
        .copied()
        .filter(|p| p["status"]["phase"] != "Succeeded")
        .collect();
    let ready = running
        .iter()
        .filter(|p| condition(p, "Ready").is_some_and(|c| c["status"] == "True"))
        .count();
    let statuses = || {
        pods.iter().flat_map(|p| {
            ["initContainerStatuses", "containerStatuses"]
                .into_iter()
                .flat_map(|key| p["status"][key].as_array().into_iter().flatten())
        })
    };
    let restarts: i64 = statuses().map(|c| number(&c["restartCount"])).sum();
    let stuck = statuses()
        .map(|c| text(&c["state"]["waiting"]["reason"]))
        .find(|reason| STUCK.contains(reason))
        .or_else(|| {
            pods.iter()
                .find(|p| p["status"]["phase"] == "Failed")
                .map(|p| text(&p["status"]["reason"]))
                .map(|reason| if reason.is_empty() { "Failed" } else { reason })
        });
    let health = match stuck {
        Some(_) => Health::Degraded,
        None if ready == running.len() => Health::Healthy,
        None => Health::Progressing,
    };
    let mut facts: Vec<Fact> = Vec::new();
    for p in pods {
        for image in images(p) {
            if !facts.contains(&image) {
                facts.push(image);
            }
        }
    }
    facts.push(ready_of(
        "Pods",
        i64::try_from(ready).unwrap_or(i64::MAX),
        i64::try_from(running.len()).unwrap_or(i64::MAX),
    ));
    facts.push(fact("Restarts", restarts.to_string()));
    if let Some(reason) = stuck {
        facts.push(fact("Reason", reason));
    }
    (Some(health), facts)
}

/// A node of `kind`: of its shape, or of a stand-in group, `example.com`,
/// with the plural `<kind>s`, for a kind the cards do not show.
#[cfg(test)]
pub fn test_node(kind: &str, object: Arc<DynamicObject>) -> Node {
    match KINDS.iter().find(|s| s.kind == kind) {
        Some(shape) => Node::shaped(shape, object),
        None => {
            let (group, version) = match kind {
                "ReplicaSet" => ("apps", "v1"),
                _ => ("example.com", "v1"),
            };
            let plural = format!("{}s", kind.to_lowercase());
            Node::passed(&walked_resource((group, version, kind, &plural)), object)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn object(value: Value) -> DynamicObject {
        serde_json::from_value(value).expect("an object")
    }

    fn read(kind: &str, value: Value, around: &Around) -> Workload {
        let shape = KINDS.iter().find(|s| s.kind == kind).expect("a shape");
        shape.read("a", Some(&object(value)), around)
    }

    fn deployment(generation: i64, spec_replicas: i64, status: Value) -> Value {
        json!({
            "apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": "a", "namespace": "shop", "generation": generation},
            "spec": {"replicas": spec_replicas, "template": {"spec": {"containers": [
                {"name": "app", "image": "ghcr.io/acme/a@sha256:1"},
            ]}}},
            "status": status,
        })
    }

    fn progressing(reason: &str) -> Value {
        json!([{"type": "Progressing", "status": "True", "reason": reason}])
    }

    #[test]
    fn a_workload_that_cannot_create_its_pods_is_degraded_and_says_why() {
        let refused = "pods \"a-1\" is forbidden: exceeded quota: appbahn, requested: requests.memory=1Gi, used: requests.memory=8Gi, limited: requests.memory=8Gi";
        let failing = deployment(
            1,
            1,
            json!({"observedGeneration": 1, "replicas": 0, "conditions": [
                {"type": "Progressing", "status": "True", "reason": "NewReplicaSetCreated"},
                {"type": "ReplicaFailure", "status": "True", "reason": "FailedCreate", "message": refused},
            ]}),
        );
        let w = read("Deployment", failing, &Around::default());
        assert_eq!(w.health, Some(Health::Degraded));
        assert_eq!(
            w.facts.last().map(|f| (f.label.as_str(), f.value.as_str())),
            Some((CANNOT_CREATE_PODS, refused))
        );
        // A StatefulSet says so only in its events: the latest refusal
        // counts while it has fewer pods than it wants.
        let event = |name: &str, message: &str, at: &str| -> Arc<Event> {
            Arc::new(
                serde_json::from_value(json!({
                    "metadata": {"name": format!("{name}.{at}"), "namespace": "shop"},
                    "involvedObject": {"kind": "StatefulSet", "name": name},
                    "reason": "FailedCreate",
                    "message": message,
                    "lastTimestamp": at,
                }))
                .expect("an event"),
            )
        };
        let around = Around {
            refused_pods: refused_pods(&[
                event("db", refused, "2026-12-28T10:00:01Z"),
                event("db", "an older refusal", "2026-12-28T10:00:00Z"),
            ]),
            ..Around::default()
        };
        let set = |replicas: i64| {
            json!({
                "metadata": {"name": "db", "generation": 1},
                "spec": {"replicas": 1, "template": {"spec": {"containers": [{"name": "db", "image": "db:1"}]}}},
                "status": {"observedGeneration": 1, "replicas": replicas},
            })
        };
        let w = read("StatefulSet", set(0), &around);
        assert_eq!(w.health, Some(Health::Degraded));
        assert_eq!(w.facts.last().map(|f| f.value.as_str()), Some(refused));
        let created = read("StatefulSet", set(1), &around);
        assert_eq!(created.health, Some(Health::Progressing));
        assert!(created.facts.iter().all(|f| f.label != CANNOT_CREATE_PODS));
    }

    #[test]
    fn a_deployment_shows_its_image_its_replicas_and_how_its_rollout_goes() {
        let around = Around::default();
        let healthy = read(
            "Deployment",
            deployment(
                2,
                2,
                json!({"observedGeneration": 2, "replicas": 2, "updatedReplicas": 2, "readyReplicas": 2,
                       "conditions": progressing("NewReplicaSetAvailable")}),
            ),
            &around,
        );
        assert_eq!(
            serde_json::to_value(&healthy).expect("json"),
            json!({"kind": "Deployment", "name": "a", "health": "healthy", "facts": [
                {"label": "Image", "value": "ghcr.io/acme/a@sha256:1"},
                {"label": "Replicas", "value": "2 of 2 ready"},
            ]})
        );
        let cases = [
            // Its new spec is not seen yet.
            (json!({"observedGeneration": 1}), Health::Progressing),
            // Pods of the old ReplicaSet remain.
            (
                json!({"observedGeneration": 2, "replicas": 3, "updatedReplicas": 2, "readyReplicas": 2}),
                Health::Progressing,
            ),
            // New pods are starting.
            (
                json!({"observedGeneration": 2, "replicas": 2, "updatedReplicas": 2, "readyReplicas": 1,
                       "conditions": progressing("ReplicaSetUpdated")}),
                Health::Progressing,
            ),
            // The rollout finished, and a pod is not ready since.
            (
                json!({"observedGeneration": 2, "replicas": 2, "updatedReplicas": 2, "readyReplicas": 1,
                       "conditions": progressing("NewReplicaSetAvailable")}),
                Health::Degraded,
            ),
            // The rollout timed out.
            (
                json!({"observedGeneration": 2, "replicas": 2, "updatedReplicas": 1, "readyReplicas": 1,
                       "conditions": [{"type": "Progressing", "status": "False", "reason": "ProgressDeadlineExceeded"}]}),
                Health::Degraded,
            ),
        ];
        for (status, health) in cases {
            let w = read("Deployment", deployment(2, 2, status.clone()), &around);
            assert_eq!(w.health, Some(health), "{status}");
        }
        let missing = KINDS[0].read("gone", None, &around);
        assert_eq!(missing.health, Some(Health::Missing));
        assert!(missing.facts.is_empty());
    }

    #[test]
    fn a_stateful_set_or_daemon_set_is_healthy_when_every_pod_is_ready() {
        let around = Around::default();
        let set = |ready: i64| {
            json!({"metadata": {"generation": 1},
                   "spec": {"replicas": 3, "template": {"spec": {"containers": [
                       {"name": "db", "image": "postgres:18"}, {"name": "exporter", "image": "exporter:1"}]}}},
                   "status": {"observedGeneration": 1, "readyReplicas": ready}})
        };
        let w = read("StatefulSet", set(3), &around);
        assert_eq!(w.health, Some(Health::Healthy));
        assert_eq!(
            serde_json::to_value(&w.facts).expect("json"),
            json!([
                {"label": "Image", "value": "postgres:18", "detail": "db"},
                {"label": "Image", "value": "exporter:1", "detail": "exporter"},
                {"label": "Replicas", "value": "3 of 3 ready"},
            ])
        );
        assert_eq!(
            read("StatefulSet", set(2), &around).health,
            Some(Health::Progressing)
        );
        let daemons = json!({"spec": {"template": {}},
                             "status": {"desiredNumberScheduled": 4, "numberReady": 4}});
        let w = read("DaemonSet", daemons, &around);
        assert_eq!(w.health, Some(Health::Healthy));
        assert_eq!(w.facts[0], fact("Pods", "4 of 4 ready"));
    }

    #[test]
    fn a_job_and_a_cron_job_show_their_last_run() {
        let around = Around::default();
        let job = |type_: &str| {
            json!({"spec": {"template": {}},
                   "status": {"conditions": [{"type": type_, "status": "True"}]}})
        };
        assert_eq!(
            read("Job", job("Complete"), &around).health,
            Some(Health::Healthy)
        );
        let failed = read("Job", job("Failed"), &around);
        assert_eq!(failed.health, Some(Health::Degraded));
        assert_eq!(failed.facts, [fact("Last run", "Failed")]);
        let cron = |status: Value| {
            json!({"spec": {"schedule": "0 * * * *", "suspend": true, "jobTemplate": {}},
                   "status": status})
        };
        let w = read(
            "CronJob",
            cron(json!({"lastScheduleTime": "2026-12-06T10:00:00Z",
                        "lastSuccessfulTime": "2026-12-06T10:00:09Z"})),
            &around,
        );
        assert_eq!(w.health, Some(Health::Healthy));
        assert_eq!(
            w.facts,
            [
                fact("Schedule", "0 * * * *"),
                fact("Suspended", "yes"),
                fact("Last run", "Succeeded"),
                fact("Last scheduled", "2026-12-06T10:00:00Z"),
            ]
        );
        let cases = [
            (json!({}), Health::Healthy),
            (
                json!({"active": [{"name": "a-1"}], "lastScheduleTime": "2026-12-06T10:00:00Z"}),
                Health::Progressing,
            ),
            (
                json!({"lastScheduleTime": "2026-12-06T11:00:00Z",
                       "lastSuccessfulTime": "2026-12-06T10:00:09Z"}),
                Health::Degraded,
            ),
        ];
        for (status, health) in cases {
            assert_eq!(
                read("CronJob", cron(status.clone()), &around).health,
                Some(health),
                "{status}"
            );
        }
    }

    fn certificate(
        name: &str,
        owner: &str,
        domain: &str,
        ready: Option<&str>,
    ) -> Arc<DynamicObject> {
        let mut c = json!({
            "apiVersion": "cert-manager.io/v1", "kind": "Certificate",
            "metadata": {"name": name, "namespace": "shop", "ownerReferences": [
                {"apiVersion": "networking.k8s.io/v1", "kind": "Ingress", "name": owner, "uid": "u"},
            ]},
            "spec": {"dnsNames": [domain]},
        });
        if let Some(ready) = ready {
            c["status"] = json!({"conditions": [{"type": "Ready", "status": ready,
                "reason": if ready == "True" { "Ready" } else { "DoesNotExist" },
                "message": if ready == "True" { "issued" } else { "the secret does not exist" }}]});
        }
        Arc::new(object(c))
    }

    #[test]
    fn an_ingress_links_each_host_with_its_certificate() {
        let objects: Vec<RenderedObject> = serde_json::from_value(json!([
            {"apiVersion": "networking.k8s.io/v1", "kind": "Ingress", "name": "a", "manifest": "ingress"},
            {"apiVersion": "cert-manager.io/v1", "kind": "Certificate", "name": "direct", "manifest": "cert"},
        ]))
        .expect("objects");
        let all = vec![
            certificate("a-tls", "a", "a.shop.apps.localhost", Some("True")),
            certificate("pending", "a", "shop.example.com", Some("False")),
            certificate("direct", "none", "www.example.com", None),
            certificate(
                "elsewhere",
                "someone-else",
                "plain.example.com",
                Some("True"),
            ),
        ];
        let around = Around {
            certificates: Some(certificates_of(all, &objects, &["a"])),
            ..Around::default()
        };
        let mut ingress = json!({
            "metadata": {"name": "a", "annotations": {"cert-manager.io/cluster-issuer": "apps"}},
            "spec": {
                "rules": [
                    {"host": "a.shop.apps.localhost"}, {"host": "shop.example.com"},
                    {"host": "www.example.com"}, {"host": "new.example.com"},
                    {"host": "plain.example.com"}, {"host": "a.shop.apps.localhost"},
                ],
                "tls": [{"hosts": ["a.shop.apps.localhost", "shop.example.com",
                                   "www.example.com", "new.example.com"]}],
            },
        });
        let w = read("Ingress", ingress.clone(), &around);
        assert_eq!(w.health, None);
        assert_eq!(
            serde_json::to_value(&w.facts).expect("json"),
            json!([
                {"label": "URL", "value": "https://a.shop.apps.localhost", "href": "https://a.shop.apps.localhost",
                 "state": {"health": "healthy", "text": "Certificate issued", "message": "issued"}},
                {"label": "URL", "value": "https://shop.example.com", "href": "https://shop.example.com",
                 "state": {"health": "progressing", "text": "Certificate: DoesNotExist",
                           "message": "the secret does not exist"}},
                {"label": "URL", "value": "https://www.example.com", "href": "https://www.example.com",
                 "state": {"health": "progressing", "text": "Certificate not issued yet"}},
                {"label": "URL", "value": "https://new.example.com", "href": "https://new.example.com",
                 "state": {"health": "progressing", "text": "No certificate yet"}},
                {"label": "URL", "value": "http://plain.example.com", "href": "http://plain.example.com"},
            ])
        );
        // Without cert-manager's annotation, a TLS host without a
        // certificate has none to wait for; without the Certificates at
        // all, no host has a state.
        ingress["metadata"]["annotations"] = json!({});
        let w = read("Ingress", ingress.clone(), &around);
        assert!(w.facts[3].state.is_none());
        let w = read("Ingress", ingress, &Around::default());
        assert!(w.facts.iter().all(|f| f.state.is_none()));
    }

    #[test]
    fn a_host_shows_the_certificate_the_instance_rendered_before_one_its_ingress_owns() {
        let objects: Vec<RenderedObject> = serde_json::from_value(json!([
            {"apiVersion": "networking.k8s.io/v1", "kind": "Ingress", "name": "a", "manifest": "ingress"},
            {"apiVersion": "cert-manager.io/v1", "kind": "Certificate", "name": "a-cert", "manifest": "certificate"},
        ]))
        .expect("objects");
        let all = vec![
            certificate("a-tls", "a", "a.shop.apps.localhost", Some("True")),
            certificate("a-cert", "none", "a.shop.apps.localhost", Some("False")),
        ];
        let around = Around {
            certificates: Some(certificates_of(all, &objects, &["a"])),
            ..Around::default()
        };
        let ingress = json!({
            "metadata": {"name": "a"},
            "spec": {
                "rules": [{"host": "a.shop.apps.localhost"}],
                "tls": [{"hosts": ["a.shop.apps.localhost"]}],
            },
        });
        let w = read("Ingress", ingress, &around);
        assert_eq!(
            w.facts[0].state.as_ref().map(|s| s.text.as_str()),
            Some("Certificate: DoesNotExist")
        );
    }

    #[test]
    fn a_service_shows_its_type_its_ports_and_its_external_address() {
        let around = Around::default();
        let w = read(
            "Service",
            json!({"spec": {"ports": [{"port": 80, "targetPort": "http"}, {"port": 53, "protocol": "UDP"}]}}),
            &around,
        );
        assert_eq!(w.health, Some(Health::Healthy));
        assert_eq!(
            w.facts,
            [fact("Type", "ClusterIP"), fact("Ports", "80/TCP, 53/UDP")]
        );
        let balancer = |status: Value| {
            json!({"spec": {"type": "LoadBalancer", "ports": [{"port": 443, "nodePort": 30443}]},
                   "status": status})
        };
        let w = read("Service", balancer(json!({})), &around);
        assert_eq!(w.health, Some(Health::Progressing));
        assert_eq!(
            w.facts,
            [
                fact("Type", "LoadBalancer"),
                fact("Ports", "443:30443/TCP"),
                fact("External address", "Pending"),
            ]
        );
        let w = read(
            "Service",
            balancer(
                json!({"loadBalancer": {"ingress": [{"ip": "203.0.113.7"}, {"hostname": "lb.example.com"}]}}),
            ),
            &around,
        );
        assert_eq!(w.health, Some(Health::Healthy));
        assert_eq!(
            w.facts[2],
            fact("External address", "203.0.113.7, lb.example.com")
        );
    }

    #[test]
    fn only_objects_of_common_kinds_are_workloads() {
        let object = |api_version: &str, kind: &str| RenderedObject {
            api_version: api_version.to_owned(),
            kind: kind.to_owned(),
            name: "a".to_owned(),
            manifest: "m".to_owned(),
            key: None,
        };
        assert!(Shape::of(&object("apps/v1", "Deployment")).is_some());
        assert!(Shape::of(&object("v1", "Service")).is_some());
        assert!(Shape::of(&object("v1", "ConfigMap")).is_none());
        assert!(Shape::of(&object("example.com/v1", "Deployment")).is_none());
        assert_eq!(
            KINDS[0].question("shop").permission(),
            "list deployments.apps in shop"
        );
        assert_eq!(
            certificate_question("shop").permission(),
            "list certificates.cert-manager.io in shop"
        );
    }

    /// An object in the namespace `shop` with its uid and owners, each
    /// `(apiVersion, kind, name, uid)`.
    fn node(
        kind: &'static str,
        name: &str,
        owners: &[(&str, &str, &str, &str)],
        rest: Value,
    ) -> Node {
        let mut value = json!({
            "apiVersion": "v1", "kind": kind,
            "metadata": {
                "name": name, "namespace": "shop", "uid": format!("{kind}/{name}"),
                "ownerReferences": owners.iter().map(|(api_version, kind, name, uid)| json!({
                    "apiVersion": api_version, "kind": kind, "name": name, "uid": uid,
                })).collect::<Vec<_>>(),
            },
        });
        if let (Some(value), Some(rest)) = (value.as_object_mut(), rest.as_object()) {
            value.extend(rest.clone());
        }
        test_node(kind, Arc::new(object(value)))
    }

    fn rendered(api_version: &str, kind: &str, name: &str) -> RenderedObject {
        RenderedObject {
            api_version: api_version.to_owned(),
            kind: kind.to_owned(),
            name: name.to_owned(),
            manifest: "m".to_owned(),
            key: None,
        }
    }

    /// What the walk finds: kind, name, and the owner it names.
    fn cards(objects: &[RenderedObject], nodes: Vec<Node>) -> Vec<(String, String, String)> {
        let tree = Tree::new(nodes);
        walk(objects, &tree)
            .iter()
            .map(|f| f.read(&Around::default()))
            .map(|w| {
                let via = w
                    .via
                    .map(|o| format!("{} {}", o.kind, o.name))
                    .unwrap_or_default();
                (w.kind, w.name, via)
            })
            .collect()
    }

    fn triples(expected: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
        expected
            .iter()
            .map(|(a, b, c)| ((*a).to_owned(), (*b).to_owned(), (*c).to_owned()))
            .collect()
    }

    fn ready_pod(image: &str) -> Value {
        json!({
            "spec": {"containers": [{"name": "postgres", "image": image}]},
            "status": {"phase": "Running", "conditions": [{"type": "Ready", "status": "True"}],
                       "containerStatuses": [{"name": "postgres", "ready": true, "restartCount": 1}]},
        })
    }

    #[test]
    fn the_walk_goes_down_through_a_kind_it_does_not_show() {
        // A database cluster of an operator's kind, which the cache does
        // not hold, owns a Service, a claim and a ReplicaSet; the
        // ReplicaSet owns two pods, and one pod a claim of its own.
        let cluster = ("example.com/v1", "Cluster", "db", "cluster-uid");
        let set = ("apps/v1", "ReplicaSet", "db-1", "ReplicaSet/db-1");
        let nodes = vec![
            node(
                "Service",
                "db-rw",
                &[cluster],
                json!({"spec": {"ports": [{"port": 5432}]}}),
            ),
            node(
                "PersistentVolumeClaim",
                "db-1",
                &[cluster],
                json!({"spec": {}}),
            ),
            node("ReplicaSet", "db-1", &[cluster], json!({})),
            node("Pod", "db-1-a", &[set], ready_pod("postgres:18")),
            node("Pod", "db-1-b", &[set], ready_pod("postgres:18")),
            node(
                "PersistentVolumeClaim",
                "scratch",
                &[("v1", "Pod", "db-1-a", "Pod/db-1-a")],
                json!({"spec": {}}),
            ),
            // Another cluster's, and one of another group by that name.
            node(
                "Service",
                "other",
                &[("example.com/v1", "Cluster", "other", "u")],
                json!({}),
            ),
            node(
                "Service",
                "lookalike",
                &[("else.example.com/v1", "Cluster", "db", "u2")],
                json!({}),
            ),
        ];
        let objects = [
            rendered("example.com/v1", "Cluster", "db"),
            rendered("v1", "Secret", "db-app"),
        ];
        assert_eq!(
            cards(&objects, nodes.clone()),
            triples(&[
                ("Service", "db-rw", "Cluster db"),
                ("PersistentVolumeClaim", "db-1", "Cluster db"),
                ("Pods", "db-1", "ReplicaSet db-1"),
                ("PersistentVolumeClaim", "scratch", "Pod db-1-a"),
            ])
        );
        let tree = Tree::new(nodes);
        let found = walk(&objects, &tree);
        let pods = found[2].read(&Around::default());
        assert_eq!(pods.health, Some(Health::Healthy));
        assert_eq!(
            pods.facts,
            [
                fact("Image", "postgres:18"),
                fact("Pods", "2 of 2 ready"),
                fact("Restarts", "2"),
            ]
        );
    }

    #[test]
    fn the_walk_goes_down_through_a_kind_a_template_observes() {
        // A Kafka cluster owns a pod set of the operator's own kind, which
        // a template observes, and a Service; the pod set owns the pods.
        let cluster = ("kafka.strimzi.io/v1", "Kafka", "events", "kafka-uid");
        let set = (
            "core.strimzi.io/v1",
            "StrimziPodSet",
            "events-nodes",
            "StrimziPodSet/events-nodes",
        );
        let nodes = vec![
            node(
                "Service",
                "events-kafka-bootstrap",
                &[cluster],
                json!({"spec": {}}),
            ),
            node("StrimziPodSet", "events-nodes", &[cluster], json!({})),
            node("Pod", "events-nodes-0", &[set], ready_pod("kafka:4.3")),
            node("Pod", "events-nodes-1", &[set], ready_pod("kafka:4.3")),
        ];
        let objects = [
            rendered("kafka.strimzi.io/v1", "Kafka", "events"),
            rendered("kafka.strimzi.io/v1", "KafkaNodePool", "nodes"),
        ];
        assert_eq!(
            cards(&objects, nodes.clone()),
            triples(&[
                ("Service", "events-kafka-bootstrap", "Kafka events"),
                ("Pods", "events-nodes", "StrimziPodSet events-nodes"),
            ])
        );
        // Without the pod set, the pods have no way up to the cluster.
        let without: Vec<Node> = nodes
            .into_iter()
            .filter(|n| n.kind != "StrimziPodSet")
            .collect();
        assert_eq!(
            cards(&objects, without),
            triples(&[("Service", "events-kafka-bootstrap", "Kafka events")])
        );
    }

    #[test]
    fn a_deployment_s_pods_get_no_card_of_their_own() {
        let deployment = ("apps/v1", "Deployment", "web", "Deployment/web");
        let set = ("apps/v1", "ReplicaSet", "web-7f", "ReplicaSet/web-7f");
        let cron = ("batch/v1", "CronJob", "nightly", "CronJob/nightly");
        let job = ("batch/v1", "Job", "nightly-1", "Job/nightly-1");
        let nodes = vec![
            node("Deployment", "web", &[], json!({"spec": {"template": {}}})),
            node("ReplicaSet", "web-7f", &[deployment], json!({})),
            node("Pod", "web-7f-a", &[set], ready_pod("web:1")),
            node(
                "CronJob",
                "nightly",
                &[],
                json!({"spec": {"jobTemplate": {}}}),
            ),
            node(
                "Job",
                "nightly-1",
                &[cron],
                json!({"spec": {"template": {}}}),
            ),
            node("Pod", "nightly-1-a", &[job], ready_pod("job:1")),
            // A StatefulSet's claims, made from its claim templates, carry
            // no owner reference.
            node(
                "StatefulSet",
                "queue",
                &[],
                json!({"spec": {
                "template": {}, "volumeClaimTemplates": [{"metadata": {"name": "data"}}]}}),
            ),
            node(
                "Pod",
                "queue-0",
                &[("apps/v1", "StatefulSet", "queue", "StatefulSet/queue")],
                ready_pod("queue:1"),
            ),
            node(
                "PersistentVolumeClaim",
                "data-queue-0",
                &[],
                json!({"spec": {}}),
            ),
            node(
                "PersistentVolumeClaim",
                "data-queue-1",
                &[],
                json!({"spec": {}}),
            ),
            node(
                "PersistentVolumeClaim",
                "data-queue-old",
                &[],
                json!({"spec": {}}),
            ),
        ];
        let objects = [
            rendered("apps/v1", "Deployment", "web"),
            rendered("batch/v1", "CronJob", "nightly"),
            rendered("apps/v1", "StatefulSet", "queue"),
        ];
        // The pods they sum up are still reached, for why they do not run.
        let tree = Tree::new(nodes.clone());
        let reached: Vec<String> = pods(&objects, &tree).iter().map(|p| p.name_any()).collect();
        assert_eq!(reached, ["web-7f-a", "nightly-1-a", "queue-0"]);
        assert_eq!(
            cards(&objects, nodes),
            triples(&[
                ("Deployment", "web", ""),
                ("CronJob", "nightly", ""),
                ("StatefulSet", "queue", ""),
                ("PersistentVolumeClaim", "data-queue-0", "StatefulSet queue"),
                ("PersistentVolumeClaim", "data-queue-1", "StatefulSet queue"),
            ])
        );
    }

    #[test]
    fn pods_that_cannot_run_are_degraded() {
        let pods = |status: Value| {
            let pod = json!({"spec": {"containers": [{"name": "app", "image": "app:1"}]}, "status": status});
            read_pods(&[&pod])
        };
        let (health, facts) = pods(json!({"phase": "Running",
            "conditions": [{"type": "Ready", "status": "False"}],
            "containerStatuses": [{"name": "app", "ready": false, "restartCount": 7,
                                   "state": {"waiting": {"reason": "CrashLoopBackOff"}}}]}));
        assert_eq!(health, Some(Health::Degraded));
        assert_eq!(
            facts,
            [
                fact("Image", "app:1"),
                fact("Pods", "0 of 1 ready"),
                fact("Restarts", "7"),
                fact("Reason", "CrashLoopBackOff"),
            ]
        );
        let cases = [
            (
                json!({"phase": "Pending", "containerStatuses": [
                {"state": {"waiting": {"reason": "ImagePullBackOff"}}}]}),
                Health::Degraded,
            ),
            (
                json!({"phase": "Failed", "reason": "Evicted"}),
                Health::Degraded,
            ),
            (
                json!({"phase": "Pending", "containerStatuses": [
                {"state": {"waiting": {"reason": "ContainerCreating"}}}]}),
                Health::Progressing,
            ),
            (json!({"phase": "Succeeded"}), Health::Healthy),
        ];
        for (status, health) in cases {
            assert_eq!(pods(status.clone()).0, Some(health), "{status}");
        }
    }

    #[test]
    fn a_loop_of_owner_references_ends_the_walk() {
        let cluster = ("example.com/v1", "Cluster", "db", "cluster-uid");
        let a = ("v1", "Service", "a", "Service/a");
        let b = ("v1", "Service", "b", "Service/b");
        let nodes = vec![
            node("Service", "a", &[cluster, b], json!({})),
            node("Service", "b", &[a], json!({})),
            node(
                "Service",
                "c",
                &[("v1", "Service", "c", "Service/c")],
                json!({}),
            ),
        ];
        let objects = [
            rendered("example.com/v1", "Cluster", "db"),
            rendered("v1", "Service", "c"),
        ];
        assert_eq!(
            cards(&objects, nodes),
            triples(&[
                ("Service", "a", "Cluster db"),
                ("Service", "b", "Service a"),
                ("Service", "c", ""),
            ])
        );
    }

    #[test]
    fn the_cache_keeps_what_the_cards_read() {
        let mut deployment = object(json!({
            "apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": "a", "managedFields": [{"manager": "m"}],
                         "annotations": {"kubectl.kubernetes.io/last-applied-configuration": "{}", "keep": "me"}},
            "spec": {"replicas": 2, "template": {"metadata": {"labels": {"a": "b"}}, "spec": {
                "containers": [{"name": "app", "image": "app:1", "env": [{"name": "A", "value": "1"}]}],
                "volumes": [{"name": "v"}]}}},
        }));
        trim(&mut deployment);
        assert!(deployment.metadata.managed_fields.is_none());
        assert_eq!(
            deployment.metadata.annotations,
            Some([("keep".to_owned(), "me".to_owned())].into())
        );
        assert_eq!(
            deployment.data["spec"],
            json!({"replicas": 2, "template": {"metadata": {"labels": {"a": "b"}},
                   "spec": {"containers": [{"name": "app", "image": "app:1"}]}}})
        );
        let mut pod = object(
            json!({"apiVersion": "v1", "kind": "Pod", "metadata": {"name": "p"},
            "spec": {"nodeName": "n", "containers": [{"name": "app", "image": "app:1", "args": ["x"]}],
                     "initContainers": [{"name": "wait", "image": "wait:1", "args": ["y"]}]}}),
        );
        trim(&mut pod);
        // The init containers' names, whose logs can be read.
        assert_eq!(
            pod.data["spec"],
            json!({"containers": [{"name": "app", "image": "app:1"}], "initContainers": [{"name": "wait"}]})
        );
    }
}
