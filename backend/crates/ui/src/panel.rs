//! The resource panel of one instance: its tree, every object it rendered
//! and, below each, what that object owns in turn, down the owner
//! references, each with its health and a short status; and the events of
//! the instance and of those objects. Read from the shared cache, as one
//! person may see it: an object below the rendered ones shows when they may
//! list its kind, and what an object they may not see owns moves up to its
//! nearest shown owner.
//!
//! The tree walks as the workloads' cards do ([`crate::workloads`]): the
//! same objects, by uid below a rendered object the cache holds and by
//! group, kind and name below one it does not, with a StatefulSet's claims
//! found by name. It keeps every object instead of summing pods up.

use std::collections::{BTreeMap, HashSet};

use appbahn_api::RenderedObject;
use k8s_openapi::api::core::v1::Event as KubeEvent;
use kube::ResourceExt;
use kube::api::DynamicObject;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::access::Question;
use crate::instances::Related;
use crate::workloads::{Around, DEPTH, Health, Node, Shape, Tree};

/// How many events the panel shows, the newest.
pub const EVENTS: usize = 100;

/// The resource panel of one instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Panel {
    /// The tree, in order: each rendered object, followed by what it owns,
    /// each object one level deeper than its owner.
    pub objects: Vec<TreeObject>,
    /// The permissions the person lacks to see some objects of the tree,
    /// or their health, such as `list pods in shop`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
    /// The events of the instance and of the objects of the tree, newest
    /// first, at most a hundred.
    pub events: Vec<Event>,
    /// The permission the person lacks to see the events, such as
    /// `list events in shop`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events_denied: Option<String>,
}

/// One object of the tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TreeObject {
    /// How deep it is: 0 for an object the instance rendered.
    pub depth: u32,
    pub kind: String,
    pub name: String,
    /// Its API group; empty for the core group.
    pub group: String,
    /// The manifest that rendered it, for one the instance rendered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest: Option<String>,
    /// The key of the item of a `forEach` manifest it was rendered for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Its health; null when its kind has none, or the person may not see
    /// it.
    #[schema(required)]
    pub health: Option<Health>,
    /// Where it is, in a few words, such as `Running` or `2 of 2 ready`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub status: String,
    /// Why, when it says.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// For a pod, the names of its containers, whose logs can be read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub containers: Vec<String>,
    /// For a pod, the names of its init containers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub init_containers: Vec<String>,
}

/// An event of the instance or an object of its tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// `Normal` or `Warning`.
    #[serde(rename = "type")]
    pub type_: String,
    /// A word for what happened, such as `Pulled` or `BackOff`.
    pub reason: String,
    pub message: String,
    /// The kind of the object it is about.
    pub kind: String,
    /// The name of the object it is about.
    pub name: String,
    /// How often it happened.
    pub count: i32,
    /// When it last happened, in RFC 3339; empty when it does not say.
    pub last: String,
}

/// An object the walk reached, before what the person may see is decided.
struct Item<'a> {
    /// Its node, when the cache holds it.
    node: Option<&'a Node>,
    /// How the instance's status names it, for one it rendered.
    rendered: Option<&'a RenderedObject>,
    children: Vec<Item<'a>>,
}

/// The tree of an instance that rendered `objects`, in `tree`, its
/// namespace, unfiltered.
fn walk<'a>(objects: &'a [RenderedObject], tree: &'a Tree) -> Vec<Item<'a>> {
    let roots: Vec<Option<usize>> = objects.iter().map(|o| tree.rendered(o)).collect();
    // A rendered object shows as rendered, not below another.
    let mut seen: HashSet<String> = roots
        .iter()
        .flatten()
        .map(|&at| tree.node(at).object.uid().unwrap_or_default())
        .collect();
    objects
        .iter()
        .zip(roots)
        .map(|(object, at)| {
            let below = match at {
                Some(at) => tree.children(at),
                None => tree.children_by_name(object),
            };
            Item {
                node: at.map(|at| tree.node(at)),
                rendered: Some(object),
                children: below
                    .into_iter()
                    .filter_map(|c| visit(tree, c, 1, &mut seen))
                    .collect(),
            }
        })
        .collect()
}

fn visit<'a>(
    tree: &'a Tree,
    at: usize,
    depth: usize,
    seen: &mut HashSet<String>,
) -> Option<Item<'a>> {
    let node = tree.node(at);
    if depth > DEPTH || !seen.insert(node.object.uid().unwrap_or_default()) {
        return None;
    }
    let children = tree
        .children(at)
        .into_iter()
        .filter_map(|c| visit(tree, c, depth + 1, seen))
        .collect();
    Some(Item {
        node: Some(node),
        rendered: None,
        children,
    })
}

/// The questions that decide what of the tree of `objects` a person sees
/// in `namespace`, of which `tree` holds the objects: listing each kind it
/// reaches, and the events.
pub fn questions(
    namespace: &str,
    objects: &[RenderedObject],
    tree: &Tree,
    related: &impl Related,
) -> Vec<Question> {
    let mut out = vec![events_question(namespace)];
    fn ask(item: &Item<'_>, namespace: &str, related: &impl Related, out: &mut Vec<Question>) {
        if let Some(q) = question(item, namespace, related)
            && !out.contains(&q)
        {
            out.push(q);
        }
        for child in &item.children {
            ask(child, namespace, related, out);
        }
    }
    for item in walk(objects, tree) {
        ask(&item, namespace, related, &mut out);
    }
    out
}

/// The question that decides whether a person sees the events in a
/// namespace.
pub fn events_question(namespace: &str) -> Question {
    Question::object("list", "", "events", namespace, "")
}

/// The question that decides whether a person sees an object, or a
/// rendered object's health: listing its kind; none for a rendered object
/// of a kind the cache does not follow, whose health nobody sees.
fn question(item: &Item<'_>, namespace: &str, related: &impl Related) -> Option<Question> {
    if let Some(node) = item.node {
        return Some(node.question(namespace));
    }
    let object = item.rendered?;
    if let Some(shape) = Shape::of(object) {
        return Some(shape.question(namespace));
    }
    let plural = related.rendered_plural(object.group(), &object.kind)?;
    Some(Question::object(
        "list",
        object.group(),
        &plural,
        namespace,
        "",
    ))
}

/// The panel of `instance`, which rendered `objects`, as a person sees it
/// who answered the [`questions`] of the same `tree` with `answers`, each
/// permission to whether they have it. A permission they were not asked
/// about counts as one they lack, without naming it.
pub fn panel(
    instance: &DynamicObject,
    objects: &[RenderedObject],
    tree: &Tree,
    related: &impl Related,
    answers: &BTreeMap<String, bool>,
) -> Panel {
    let namespace = instance.namespace().unwrap_or_default();
    let items = walk(objects, tree);
    let mut lacking: Vec<String> = Vec::new();
    let mut shown: Vec<TreeObject> = Vec::new();
    // The uids of the objects shown, and the kinds and names of the
    // rendered objects the cache does not hold, whose events show.
    let mut uids: HashSet<String> = instance.uid().into_iter().collect();
    let mut named: HashSet<(String, String)> = HashSet::new();
    let context = Context {
        namespace: &namespace,
        related,
        answers,
    };
    for item in &items {
        context.flatten(item, 0, &mut shown, &mut lacking, &mut uids, &mut named);
    }
    let events_permission = events_question(&namespace).permission();
    let (events, events_denied) = match answers.get(&events_permission) {
        Some(true) => (events(related.events(&namespace), &uids, &named), None),
        Some(false) => (Vec::new(), Some(events_permission)),
        None => (Vec::new(), None),
    };
    Panel {
        objects: shown,
        denied: lacking,
        events,
        events_denied,
    }
}

struct Context<'a, R> {
    namespace: &'a str,
    related: &'a R,
    answers: &'a BTreeMap<String, bool>,
}

impl<R: Related> Context<'_, R> {
    /// Whether the person may see `item`, or a rendered one's health: only
    /// when they answered yes to its question; the permission they lack,
    /// when they answered no.
    fn allowed(&self, item: &Item<'_>) -> Result<bool, String> {
        let Some(permission) = question(item, self.namespace, self.related).map(|q| q.permission())
        else {
            return Ok(false);
        };
        match self.answers.get(&permission) {
            Some(true) => Ok(true),
            Some(false) => Err(permission),
            None => Ok(false),
        }
    }

    /// Adds `item` at `depth`, then what it owns, to `out`; an object the
    /// person may not see leaves room for what it owns, one level up.
    fn flatten(
        &self,
        item: &Item<'_>,
        depth: u32,
        out: &mut Vec<TreeObject>,
        lacking: &mut Vec<String>,
        uids: &mut HashSet<String>,
        named: &mut HashSet<(String, String)>,
    ) {
        let allowed = match self.allowed(item) {
            Ok(allowed) => allowed,
            Err(permission) => {
                if !lacking.contains(&permission) {
                    lacking.push(permission);
                }
                false
            }
        };
        let rendered = item.rendered.is_some();
        if !allowed && !rendered {
            for child in &item.children {
                self.flatten(child, depth, out, lacking, uids, named);
            }
            return;
        }
        let at = out.len();
        out.push(read(item, depth, allowed, self.related));
        // Its events show with it: by uid, or by kind and name for a
        // rendered object the cache does not hold.
        match (item.node, item.rendered) {
            (Some(node), _) if allowed => {
                uids.insert(node.object.uid().unwrap_or_default());
            }
            (None, Some(o)) => {
                named.insert((o.kind.clone(), o.name.clone()));
            }
            _ => {}
        }
        let before = out.len();
        for child in &item.children {
            self.flatten(child, depth + 1, out, lacking, uids, named);
        }
        // A kind the walk passes through, such as a ReplicaSet, shows only
        // with something below it.
        let passed = item.node.is_some_and(Node::metadata_only);
        if passed && !rendered && out.len() == before {
            out.truncate(at);
            if let Some(node) = item.node {
                uids.remove(&node.object.uid().unwrap_or_default());
            }
        }
    }
}

/// The row of `item` at `depth`; with its health and status when the
/// person may see them.
fn read(item: &Item<'_>, depth: u32, allowed: bool, related: &impl Related) -> TreeObject {
    let (kind, name, group) = match (item.node, item.rendered) {
        (_, Some(o)) => (o.kind.clone(), o.name.clone(), o.group().to_owned()),
        (Some(n), None) => (n.kind.clone(), n.object.name_any(), n.group.clone()),
        (None, None) => Default::default(),
    };
    let (health, status, message) = if allowed {
        state(item, related)
    } else {
        (None, String::new(), String::new())
    };
    let names = |key: &str| -> Vec<String> {
        item.node
            .filter(|n| allowed && n.shape.is_some_and(|s| s.kind == "Pod"))
            .map(|n| {
                n.object.data["spec"][key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c["name"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    TreeObject {
        depth,
        kind,
        name,
        group,
        manifest: item.rendered.map(|o| o.manifest.clone()),
        key: item.rendered.and_then(|o| o.key.clone()),
        health,
        status,
        message,
        containers: names("containers"),
        init_containers: names("initContainers"),
    }
}

/// The health, status and message of `item`.
fn state(item: &Item<'_>, related: &impl Related) -> (Option<Health>, String, String) {
    let Some(node) = item.node else {
        // Rendered, and not in the cluster, for a kind the cache follows.
        let followed = item.rendered.is_some_and(|o| {
            Shape::of(o).is_some() || related.rendered_plural(o.group(), &o.kind).is_some()
        });
        return if followed {
            (Some(Health::Missing), "Not found".to_owned(), String::new())
        } else {
            (None, String::new(), String::new())
        };
    };
    let value = serde_json::to_value(node.object.as_ref()).unwrap_or_default();
    match node.shape {
        Some(shape) if shape.kind == "Pod" => pod(&value),
        Some(shape) if shape.kind == "PersistentVolumeClaim" => {
            let phase = text(&value["status"]["phase"]);
            let health = match phase {
                "Bound" => Health::Healthy,
                "Lost" => Health::Degraded,
                _ => Health::Progressing,
            };
            (Some(health), phase.to_owned(), String::new())
        }
        Some(shape) => {
            let name = node.object.name_any();
            let workload = shape.read(&name, Some(node.object.as_ref()), &Around::default());
            let status = workload
                .facts
                .iter()
                .find(|f| {
                    matches!(
                        f.label.as_str(),
                        "Replicas" | "Pods" | "Last run" | "Type" | "URL"
                    )
                })
                .map(|f| f.value.clone())
                .unwrap_or_default();
            (workload.health, status, String::new())
        }
        None if node.metadata_only() => (None, String::new(), String::new()),
        None => conditions(&value),
    }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// The condition `type_` of an object's status.
fn condition<'a>(object: &'a Value, type_: &str) -> Option<&'a Value> {
    object["status"]["conditions"]
        .as_array()?
        .iter()
        .find(|c| c["type"] == type_)
}

/// A pod: Degraded when a container cannot run or it failed, Healthy when
/// it is ready or ran to completion, else Progressing; its status is why it
/// cannot run, or its phase.
fn pod(p: &Value) -> (Option<Health>, String, String) {
    let phase = text(&p["status"]["phase"]);
    let waiting = ["initContainerStatuses", "containerStatuses"]
        .into_iter()
        .flat_map(|key| p["status"][key].as_array().into_iter().flatten())
        .map(|c| &c["state"]["waiting"])
        .find(|w| crate::workloads::STUCK.contains(&text(&w["reason"])));
    if let Some(w) = waiting {
        return (
            Some(Health::Degraded),
            text(&w["reason"]).to_owned(),
            text(&w["message"]).to_owned(),
        );
    }
    let message = text(&p["status"]["message"]).to_owned();
    match phase {
        "Failed" => {
            let reason = text(&p["status"]["reason"]);
            let status = if reason.is_empty() { "Failed" } else { reason };
            (Some(Health::Degraded), status.to_owned(), message)
        }
        "Succeeded" => (Some(Health::Healthy), phase.to_owned(), message),
        _ => {
            let ready = condition(p, "Ready").is_some_and(|c| c["status"] == "True");
            let health = if ready {
                Health::Healthy
            } else {
                Health::Progressing
            };
            let status = if phase.is_empty() { "Pending" } else { phase };
            (Some(health), status.to_owned(), message)
        }
    }
}

/// An object of a kind without a health of its own, from its conditions:
/// Healthy when `Ready` holds, Degraded when `Stalled` or `Failed` holds,
/// else Progressing; no health when it reports no conditions.
pub fn conditions(object: &Value) -> (Option<Health>, String, String) {
    let holds = |type_: &str| condition(object, type_).is_some_and(|c| c["status"] == "True");
    let has_conditions = object["status"]["conditions"]
        .as_array()
        .is_some_and(|c| !c.is_empty());
    if !has_conditions {
        return (None, String::new(), String::new());
    }
    let words = |c: Option<&Value>, otherwise: &str| {
        let reason = c.map_or("", |c| text(&c["reason"]));
        let message = c.map_or("", |c| text(&c["message"])).to_owned();
        (
            if reason.is_empty() { otherwise } else { reason }.to_owned(),
            message,
        )
    };
    let current = match (
        object["metadata"]["generation"].as_i64(),
        object["status"]["observedGeneration"].as_i64(),
    ) {
        (Some(generation), Some(observed)) => observed >= generation,
        _ => true,
    };
    if let Some(failed) = ["Stalled", "Failed"].into_iter().find(|t| holds(t)) {
        let (status, message) = words(condition(object, failed), failed);
        return (Some(Health::Degraded), status, message);
    }
    let ready = condition(object, "Ready");
    if current && holds("Ready") {
        let (status, message) = words(ready, "Ready");
        return (Some(Health::Healthy), status, message);
    }
    let (status, message) = words(ready, "Not ready");
    (Some(Health::Progressing), status, message)
}

/// The events among `all` about an object whose uid is in `uids`, or whose
/// kind and name are in `named`, newest first, at most [`EVENTS`].
fn events(
    all: Vec<std::sync::Arc<KubeEvent>>,
    uids: &HashSet<String>,
    named: &HashSet<(String, String)>,
) -> Vec<Event> {
    let mut found: Vec<(Option<k8s_openapi::jiff::Timestamp>, Event)> = all
        .iter()
        .filter(|e| {
            let about = &e.involved_object;
            let name = (
                about.kind.clone().unwrap_or_default(),
                about.name.clone().unwrap_or_default(),
            );
            about.uid.as_ref().is_some_and(|u| uids.contains(u)) || named.contains(&name)
        })
        .map(|e| {
            // A series names its latest occurrence in `lastObservedTime`;
            // `eventTime` is its first.
            let when = e
                .series
                .as_ref()
                .and_then(|s| s.last_observed_time.as_ref())
                .map(|t| t.0)
                .or_else(|| e.last_timestamp.as_ref().map(|t| t.0))
                .or_else(|| e.event_time.as_ref().map(|t| t.0))
                .or_else(|| e.first_timestamp.as_ref().map(|t| t.0))
                .or_else(|| e.metadata.creation_timestamp.as_ref().map(|t| t.0));
            let count = e
                .series
                .as_ref()
                .and_then(|s| s.count)
                .or(e.count)
                .unwrap_or(1);
            let event = Event {
                type_: e.type_.clone().unwrap_or_else(|| "Normal".to_owned()),
                reason: e.reason.clone().unwrap_or_default(),
                message: e.message.clone().unwrap_or_default(),
                kind: e.involved_object.kind.clone().unwrap_or_default(),
                name: e.involved_object.name.clone().unwrap_or_default(),
                count,
                last: when.map(|t| t.to_string()).unwrap_or_default(),
            };
            (when, event)
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    found.truncate(EVENTS);
    found.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    use appbahn_api::{ResourceClaim, ResourceGrant};
    use serde_json::json;

    use super::*;
    use crate::workloads::{test_node, walked_resource};

    /// A namespace's objects, events and the custom kinds the cache
    /// follows.
    #[derive(Default)]
    struct Stand {
        nodes: Vec<Node>,
        events: Vec<Arc<KubeEvent>>,
        /// Group, kind and plural of each custom kind followed.
        followed: Vec<(&'static str, &'static str, &'static str)>,
    }

    impl Related for Stand {
        fn crds_of(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
        fn instance(&self, _: &str, _: &str, _: &str) -> Option<Arc<DynamicObject>> {
            None
        }
        fn grants(&self, _: &str) -> Vec<Arc<ResourceGrant>> {
            Vec::new()
        }
        fn claims(&self, _: &str) -> Vec<Arc<ResourceClaim>> {
            Vec::new()
        }
        fn namespace_labels(&self) -> BTreeMap<String, BTreeMap<String, String>> {
            BTreeMap::new()
        }
        fn nodes(&self, _: &str) -> Vec<Node> {
            self.nodes.clone()
        }
        fn certificates(&self, _: &str) -> Option<Vec<Arc<DynamicObject>>> {
            None
        }
        fn rendered_plural(&self, group: &str, kind: &str) -> Option<String> {
            self.followed
                .iter()
                .find(|(g, k, _)| *g == group && *k == kind)
                .map(|(_, _, p)| (*p).to_owned())
        }
        fn events(&self, _: &str) -> Vec<Arc<KubeEvent>> {
            self.events.clone()
        }
    }

    fn object(value: Value) -> Arc<DynamicObject> {
        Arc::new(serde_json::from_value(value).expect("an object"))
    }

    /// An object of `kind` in `shop`, its uid `<kind>/<name>`, owned by
    /// `owner`, `(apiVersion, kind, name)`.
    fn node(kind: &str, name: &str, owner: Option<(&str, &str, &str)>, rest: Value) -> Node {
        let owners: Vec<Value> = owner
            .into_iter()
            .map(|(api_version, kind, name)| {
                json!({"apiVersion": api_version, "kind": kind, "name": name, "uid": format!("{kind}/{name}")})
            })
            .collect();
        let mut value = json!({
            "apiVersion": "v1", "kind": kind,
            "metadata": {"name": name, "namespace": "shop", "uid": format!("{kind}/{name}"), "ownerReferences": owners},
        });
        if let (Some(value), Some(rest)) = (value.as_object_mut(), rest.as_object()) {
            value.extend(rest.clone());
        }
        test_node(kind, object(value))
    }

    /// A database operator's cluster, of a kind a template renders, with
    /// its `Ready` condition.
    fn cluster(name: &str, ready: &str) -> Node {
        let value = json!({
            "apiVersion": "postgresql.cnpg.io/v1", "kind": "Cluster",
            "metadata": {"name": name, "namespace": "shop", "uid": format!("Cluster/{name}"), "generation": 1},
            "status": {"observedGeneration": 1, "conditions": [
                {"type": "Ready", "status": ready, "reason": if ready == "True" { "ClusterIsReady" } else { "ClusterIsNotReady" }, "message": "Cluster is ready"},
            ]},
        });
        Node::passed(
            &walked_resource(("postgresql.cnpg.io", "v1", "Cluster", "clusters")),
            object(value),
        )
    }

    fn running(ready: bool) -> Value {
        json!({
            "spec": {"containers": [{"name": "app", "image": "app:1"}]},
            "status": {"phase": "Running", "conditions": [{"type": "Ready", "status": if ready { "True" } else { "False" }}]},
        })
    }

    fn rendered(api_version: &str, kind: &str, name: &str, key: Option<&str>) -> RenderedObject {
        RenderedObject {
            api_version: api_version.to_owned(),
            kind: kind.to_owned(),
            name: name.to_owned(),
            manifest: kind.to_lowercase(),
            key: key.map(str::to_owned),
        }
    }

    fn instance() -> DynamicObject {
        serde_json::from_value(json!({
            "apiVersion": "templates.example.com/v1", "kind": "Store",
            "metadata": {"name": "shop", "namespace": "shop", "uid": "Store/shop"},
        }))
        .expect("an instance")
    }

    /// The store of a web app and a database: a ConfigMap, which the cache
    /// does not hold; a Deployment with its current ReplicaSet and pod and
    /// an old, empty ReplicaSet; its Service; a database cluster with its
    /// Service, claim and a pod that cannot start; a Deployment that is not
    /// there.
    fn shop() -> (Vec<RenderedObject>, Stand) {
        let objects = vec![
            rendered("v1", "ConfigMap", "shop-config", Some("a")),
            rendered("apps/v1", "Deployment", "shop", None),
            rendered("v1", "Service", "shop", None),
            rendered("postgresql.cnpg.io/v1", "Cluster", "db", None),
            rendered("apps/v1", "Deployment", "gone", None),
        ];
        let deployment = ("apps/v1", "Deployment", "shop");
        let current = ("apps/v1", "ReplicaSet", "shop-2");
        let db = ("postgresql.cnpg.io/v1", "Cluster", "db");
        let stuck = json!({
            "spec": {"containers": [{"name": "postgres", "image": "pg:18"}], "initContainers": [{"name": "bootstrap"}]},
            "status": {"phase": "Pending", "containerStatuses": [{"name": "postgres", "restartCount": 3,
                "state": {"waiting": {"reason": "CrashLoopBackOff", "message": "back-off 40s restarting"}}}]},
        });
        let stand = Stand {
            nodes: vec![
                node(
                    "Deployment",
                    "shop",
                    None,
                    json!({"spec": {"replicas": 1, "template": {"spec": {"containers": [{"name": "app", "image": "app:1"}]}}},
                           "status": {"replicas": 1, "updatedReplicas": 1, "readyReplicas": 1}}),
                ),
                node("ReplicaSet", "shop-1", Some(deployment), Value::Null),
                node("ReplicaSet", "shop-2", Some(deployment), Value::Null),
                node("Pod", "shop-2-abc", Some(current), running(true)),
                node(
                    "Service",
                    "shop",
                    None,
                    json!({"spec": {"type": "ClusterIP"}}),
                ),
                cluster("db", "True"),
                node(
                    "Service",
                    "db-rw",
                    Some(db),
                    json!({"spec": {"type": "ClusterIP"}}),
                ),
                node(
                    "PersistentVolumeClaim",
                    "db-1",
                    Some(db),
                    json!({"status": {"phase": "Bound"}}),
                ),
                node("Pod", "db-1", Some(db), stuck),
            ],
            followed: vec![("postgresql.cnpg.io", "Cluster", "clusters")],
            ..Stand::default()
        };
        (objects, stand)
    }

    /// The panel of `objects` in `stand` as a person sees it who answers
    /// each question yes, but for the permissions `denied`.
    fn as_answered(objects: &[RenderedObject], stand: &Stand, denied: &BTreeSet<String>) -> Panel {
        let tree = Tree::new(stand.nodes.clone());
        let answers: BTreeMap<String, bool> = questions("shop", objects, &tree, stand)
            .iter()
            .map(|q| {
                let permission = q.permission();
                let allowed = !denied.contains(&permission);
                (permission, allowed)
            })
            .collect();
        panel(&instance(), objects, &tree, stand, &answers)
    }

    /// The tree's rows as depth, kind, name, health and status.
    fn rows(panel: &Panel) -> Vec<(u32, String, String, Option<Health>, String)> {
        panel
            .objects
            .iter()
            .map(|o| {
                (
                    o.depth,
                    o.kind.clone(),
                    o.name.clone(),
                    o.health,
                    o.status.clone(),
                )
            })
            .collect()
    }

    fn row(
        depth: u32,
        kind: &str,
        name: &str,
        health: Option<Health>,
        status: &str,
    ) -> (u32, String, String, Option<Health>, String) {
        (
            depth,
            kind.to_owned(),
            name.to_owned(),
            health,
            status.to_owned(),
        )
    }

    #[test]
    fn the_tree_lists_each_rendered_object_and_what_it_owns_each_with_its_health() {
        let (objects, stand) = shop();
        let panel = as_answered(&objects, &stand, &BTreeSet::new());
        assert_eq!(
            rows(&panel),
            [
                row(0, "ConfigMap", "shop-config", None, ""),
                row(
                    0,
                    "Deployment",
                    "shop",
                    Some(Health::Healthy),
                    "1 of 1 ready"
                ),
                // The old ReplicaSet owns nothing and does not show.
                row(1, "ReplicaSet", "shop-2", None, ""),
                row(2, "Pod", "shop-2-abc", Some(Health::Healthy), "Running"),
                row(0, "Service", "shop", Some(Health::Healthy), "ClusterIP"),
                row(0, "Cluster", "db", Some(Health::Healthy), "ClusterIsReady"),
                row(1, "Service", "db-rw", Some(Health::Healthy), "ClusterIP"),
                row(
                    1,
                    "PersistentVolumeClaim",
                    "db-1",
                    Some(Health::Healthy),
                    "Bound"
                ),
                row(1, "Pod", "db-1", Some(Health::Degraded), "CrashLoopBackOff"),
                row(0, "Deployment", "gone", Some(Health::Missing), "Not found"),
            ]
        );
        let config = &panel.objects[0];
        assert_eq!(config.manifest.as_deref(), Some("configmap"));
        assert_eq!(config.key.as_deref(), Some("a"));
        assert_eq!(panel.objects[2].manifest, None);
        assert_eq!(panel.objects[8].message, "back-off 40s restarting");
        assert_eq!(panel.objects[8].containers, ["postgres"]);
        assert_eq!(panel.objects[8].init_containers, ["bootstrap"]);
        assert!(panel.objects[1].containers.is_empty());
        assert_eq!(panel.objects[5].group, "postgresql.cnpg.io");
        assert!(panel.denied.is_empty());
    }

    #[test]
    fn a_rendered_object_the_cache_does_not_hold_shows_what_it_owns_by_name() {
        // The kind is not followed: no health, no Missing, and what names it
        // as owner shows below it.
        let (objects, mut stand) = shop();
        stand.followed.clear();
        stand.nodes.retain(|n| n.kind != "Cluster");
        let panel = as_answered(&objects, &stand, &BTreeSet::new());
        let rows = rows(&panel);
        assert_eq!(rows[5], row(0, "Cluster", "db", None, ""));
        assert_eq!(
            rows[6],
            row(1, "Service", "db-rw", Some(Health::Healthy), "ClusterIP")
        );
    }

    #[test]
    fn what_a_person_may_not_list_is_left_out_and_what_it_owns_moves_up() {
        let (objects, stand) = shop();
        let denied: BTreeSet<String> = [
            "list replicasets.apps in shop",
            "list clusters.postgresql.cnpg.io in shop",
            "list persistentvolumeclaims in shop",
            "list events in shop",
        ]
        .map(str::to_owned)
        .into();
        let panel = as_answered(&objects, &stand, &denied);
        assert_eq!(
            rows(&panel),
            [
                row(0, "ConfigMap", "shop-config", None, ""),
                row(
                    0,
                    "Deployment",
                    "shop",
                    Some(Health::Healthy),
                    "1 of 1 ready"
                ),
                // The pod moves up past its ReplicaSet.
                row(1, "Pod", "shop-2-abc", Some(Health::Healthy), "Running"),
                row(0, "Service", "shop", Some(Health::Healthy), "ClusterIP"),
                // A rendered object shows by its name, without its health.
                row(0, "Cluster", "db", None, ""),
                row(1, "Service", "db-rw", Some(Health::Healthy), "ClusterIP"),
                row(1, "Pod", "db-1", Some(Health::Degraded), "CrashLoopBackOff"),
                row(0, "Deployment", "gone", Some(Health::Missing), "Not found"),
            ]
        );
        assert_eq!(
            panel.denied,
            [
                "list replicasets.apps in shop",
                "list clusters.postgresql.cnpg.io in shop",
                "list persistentvolumeclaims in shop",
            ]
        );
        assert!(panel.events.is_empty());
        assert_eq!(panel.events_denied.as_deref(), Some("list events in shop"));

        // Without pods and Deployments: no pod, and the Deployments by
        // their names alone.
        let denied: BTreeSet<String> = ["list pods in shop", "list deployments.apps in shop"]
            .map(str::to_owned)
            .into();
        let panel = as_answered(&objects, &stand, &denied);
        assert!(panel.objects.iter().all(|o| o.kind != "Pod"));
        // The ReplicaSet owns nothing the person sees.
        assert!(panel.objects.iter().all(|o| o.kind != "ReplicaSet"));
        let gone = panel
            .objects
            .iter()
            .find(|o| o.name == "gone")
            .expect("gone");
        assert_eq!(gone.health, None);
        assert_eq!(
            panel.denied,
            ["list deployments.apps in shop", "list pods in shop"]
        );
    }

    #[test]
    fn the_questions_ask_for_each_kind_the_tree_reaches_and_the_events() {
        let (objects, stand) = shop();
        let tree = Tree::new(stand.nodes.clone());
        let asked: Vec<String> = questions("shop", &objects, &tree, &stand)
            .iter()
            .map(Question::permission)
            .collect();
        assert_eq!(
            asked,
            [
                "list events in shop",
                "list deployments.apps in shop",
                "list replicasets.apps in shop",
                "list pods in shop",
                "list services in shop",
                "list clusters.postgresql.cnpg.io in shop",
                "list persistentvolumeclaims in shop",
            ]
        );
    }

    #[test]
    fn an_object_without_a_health_of_its_own_reads_its_conditions() {
        let with = |generation: i64, conditions: Value| json!({"metadata": {"generation": generation}, "status": {"observedGeneration": 1, "conditions": conditions}});
        let ready =
            json!({"type": "Ready", "status": "True", "reason": "ClusterIsReady", "message": "ok"});
        assert_eq!(
            conditions(&with(1, json!([ready]))),
            (
                Some(Health::Healthy),
                "ClusterIsReady".to_owned(),
                "ok".to_owned()
            )
        );
        // A spec the operator has not seen yet is not ready yet.
        assert_eq!(
            conditions(&with(2, json!([ready]))).0,
            Some(Health::Progressing)
        );
        let not_ready =
            json!({"type": "Ready", "status": "False", "reason": "", "message": "waiting"});
        assert_eq!(
            conditions(&with(1, json!([not_ready]))),
            (
                Some(Health::Progressing),
                "Not ready".to_owned(),
                "waiting".to_owned()
            )
        );
        let stalled =
            json!({"type": "Stalled", "status": "True", "reason": "BadConfig", "message": "no"});
        assert_eq!(
            conditions(&with(1, json!([not_ready, stalled]))),
            (
                Some(Health::Degraded),
                "BadConfig".to_owned(),
                "no".to_owned()
            )
        );
        let failed = json!({"type": "Failed", "status": "True"});
        assert_eq!(
            conditions(&with(1, json!([failed]))),
            (Some(Health::Degraded), "Failed".to_owned(), String::new())
        );
        assert_eq!(
            conditions(&with(1, json!([]))),
            (None, String::new(), String::new())
        );
        assert_eq!(conditions(&json!({"status": {}})).0, None);
    }

    fn event(uid: &str, kind: &str, name: &str, reason: &str, last: &str) -> Arc<KubeEvent> {
        Arc::new(
            serde_json::from_value(json!({
                "metadata": {"name": format!("{name}.{reason}"), "namespace": "shop"},
                "involvedObject": {"uid": uid, "kind": kind, "name": name},
                "type": if reason == "BackOff" { "Warning" } else { "Normal" },
                "reason": reason, "message": format!("{reason} {name}"), "count": 2,
                "lastTimestamp": last,
            }))
            .expect("an event"),
        )
    }

    #[test]
    fn the_events_are_those_of_the_instance_and_its_tree_newest_first() {
        let (objects, mut stand) = shop();
        stand.events = vec![
            event(
                "Store/shop",
                "Store",
                "shop",
                "Rendered",
                "2026-12-19T10:00:00Z",
            ),
            event("Pod/db-1", "Pod", "db-1", "BackOff", "2026-12-19T10:05:00Z"),
            // A rendered object the cache does not hold, by kind and name.
            event(
                "cm",
                "ConfigMap",
                "shop-config",
                "Updated",
                "2026-12-19T10:01:00Z",
            ),
            // Another instance's pod, and an old ReplicaSet the tree leaves
            // out.
            event(
                "Pod/other",
                "Pod",
                "other",
                "Pulled",
                "2026-12-19T10:06:00Z",
            ),
            event(
                "ReplicaSet/shop-1",
                "ReplicaSet",
                "shop-1",
                "Deleted",
                "2026-12-19T10:07:00Z",
            ),
        ];
        let panel = as_answered(&objects, &stand, &BTreeSet::new());
        let seen: Vec<(&str, &str, &str)> = panel
            .events
            .iter()
            .map(|e| (e.type_.as_str(), e.reason.as_str(), e.name.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                ("Warning", "BackOff", "db-1"),
                ("Normal", "Updated", "shop-config"),
                ("Normal", "Rendered", "shop"),
            ]
        );
        let first = &panel.events[0];
        assert_eq!(first.kind, "Pod");
        assert_eq!(first.count, 2);
        assert_eq!(first.message, "BackOff db-1");
        assert_eq!(first.last, "2026-12-19T10:05:00Z");

        // At most a hundred, the newest.
        stand.events = (0..150)
            .map(|i| {
                event(
                    "Store/shop",
                    "Store",
                    "shop",
                    "Rendered",
                    &format!("2026-12-19T10:{:02}:{:02}Z", i / 60, i % 60),
                )
            })
            .collect();
        let panel = as_answered(&objects, &stand, &BTreeSet::new());
        assert_eq!(panel.events.len(), EVENTS);
        assert_eq!(panel.events[0].last, "2026-12-19T10:02:29Z");
    }

    #[test]
    fn an_object_of_a_kind_the_person_was_not_asked_about_does_not_show() {
        // The questions are asked before the instance's pods appear, and
        // answered yes; the pods appear before the panel is read.
        let (objects, mut before) = shop();
        before.nodes.retain(|n| n.kind != "Pod");
        let asked = Tree::new(before.nodes.clone());
        let answers: BTreeMap<String, bool> = questions("shop", &objects, &asked, &before)
            .iter()
            .map(|q| (q.permission(), true))
            .collect();
        assert!(!answers.contains_key("list pods in shop"));
        let (_, mut after) = shop();
        after.events = vec![event(
            "Pod/db-1",
            "Pod",
            "db-1",
            "BackOff",
            "2026-12-19T10:05:00Z",
        )];
        let tree = Tree::new(after.nodes.clone());
        let panel = panel(&instance(), &objects, &tree, &after, &answers);
        assert!(panel.objects.iter().all(|o| o.kind != "Pod"));
        assert!(panel.events.is_empty());
        // Not asked is not named as lacking.
        assert!(panel.denied.is_empty());
        assert_eq!(panel.events_denied, None);
    }

    #[test]
    fn an_event_reported_as_a_series_shows_when_it_last_happened() {
        let (objects, mut stand) = shop();
        let series = Arc::new(
            serde_json::from_value(json!({
                "metadata": {"name": "db-1.BackOff", "namespace": "shop"},
                "involvedObject": {"uid": "Pod/db-1", "kind": "Pod", "name": "db-1"},
                "type": "Warning", "reason": "BackOff", "message": "Back-off restarting",
                "eventTime": "2026-12-19T09:00:00.000000Z",
                "series": {"count": 7, "lastObservedTime": "2026-12-19T10:30:00.000000Z"},
            }))
            .expect("an event"),
        );
        stand.events = vec![
            series,
            event(
                "Store/shop",
                "Store",
                "shop",
                "Rendered",
                "2026-12-19T10:00:00Z",
            ),
        ];
        let panel = as_answered(&objects, &stand, &BTreeSet::new());
        let reasons: Vec<&str> = panel.events.iter().map(|e| e.reason.as_str()).collect();
        assert_eq!(reasons, ["BackOff", "Rendered"]);
        assert_eq!(panel.events[0].last, "2026-12-19T10:30:00Z");
        assert_eq!(panel.events[0].count, 7);
    }
}
