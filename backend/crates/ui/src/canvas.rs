//! A namespace's instances as a graph: each instance is a node, each filled
//! slot an edge from the instance to what fills it, labelled with the slot.
//! What fills a slot and is not one of the instances listed, a resource
//! another namespace grants or one the person may not list, is a node of
//! its own, with what the instance that uses it knows of it.
//!
//! The nodes come in reading order: the apps first, then what they use,
//! breadth first, then each of the rest that nothing uses, followed by what
//! it uses.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Serialize;
use utoipa::ToSchema;

use appbahn_api::ResourceTemplate;

use crate::changes::FormSlot;
use crate::instances::Instance;
use crate::status::Dependency;

/// The canvas of a namespace.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct Canvas {
    /// In reading order.
    pub nodes: Vec<CanvasNode>,
    /// In the order of the nodes they start from, then of their slots.
    pub edges: Vec<CanvasEdge>,
}

/// One node of the canvas.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CanvasNode {
    /// `<namespace>/<crd or kind>/<name>`, unique on the canvas.
    pub id: String,
    pub kind: String,
    pub name: String,
    /// Its kind's CRD name, `<plural>.<group>`, when a template generates
    /// the kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crd: Option<String>,
    /// Its namespace, for a resource another namespace grants.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Whether it is one of the namespace's instances listed beside the
    /// canvas, which then says the rest of what it shows.
    pub listed: bool,
    /// Whether it is an app.
    pub app: bool,
    /// For a node not listed: whether it is ready, as every instance that
    /// uses it reports, and for a granted resource, each one's tenant of it
    /// too.
    pub ready: bool,
    /// Whether the person may read it, so its own view opens.
    pub readable: bool,
    /// The contracts its template provides: the slots it may fill.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<String>,
    /// For one of the namespace's instances, its template's slots, by name,
    /// which its `spec.dependencies` fills; `*` takes resources of any
    /// name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub slots: BTreeMap<String, FormSlot>,
}

/// One filled slot, or one entry of a list slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct CanvasEdge {
    /// `<source>><slot>/<entry>`, unique on the canvas.
    pub id: String,
    /// The node of the instance whose slot it is.
    pub source: String,
    /// The node that fills it.
    pub target: String,
    pub slot: String,
    /// The entry's name, in a list slot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Whether what fills it is ready.
    pub ready: bool,
}

fn id(namespace: &str, kind: &str, name: &str) -> String {
    format!("{namespace}/{kind}/{name}")
}

/// The node a dependency of an instance in `namespace` is.
fn target(namespace: &str, d: &Dependency) -> String {
    id(
        d.namespace.as_deref().unwrap_or(namespace),
        d.crd.as_deref().unwrap_or(&d.kind),
        &d.name,
    )
}

/// The canvas of the instances listed in `namespace`, where `is_app` says
/// which of them are apps.
pub fn graph(
    namespace: &str,
    instances: &[Instance],
    is_app: impl Fn(&Instance) -> bool,
) -> Canvas {
    let listed: BTreeMap<String, &Instance> = instances
        .iter()
        .map(|i| (id(namespace, &i.crd, &i.name), i))
        .collect();
    // What fills slots and is not listed: ready only when every use of it
    // is, since each consumer of a granted resource has a tenant of its own,
    // and readable when any use says so.
    let mut unlisted: BTreeMap<String, CanvasNode> = BTreeMap::new();
    for d in instances.iter().flat_map(|i| &i.dependencies) {
        let at = target(namespace, d);
        if listed.contains_key(&at) {
            continue;
        }
        let shared = d.namespace.as_deref().filter(|n| *n != namespace);
        unlisted
            .entry(at.clone())
            .and_modify(|n| {
                n.ready &= d.ready;
                n.readable |= d.readable;
            })
            .or_insert_with(|| CanvasNode {
                id: at,
                kind: d.kind.clone(),
                name: d.name.clone(),
                crd: d.crd.clone(),
                namespace: shared.map(str::to_owned),
                listed: false,
                app: false,
                ready: d.ready,
                readable: d.readable,
                provides: Vec::new(),
                slots: BTreeMap::new(),
            });
    }

    let node = |at: &str| -> CanvasNode {
        match listed.get(at) {
            Some(i) => CanvasNode {
                id: at.to_owned(),
                kind: i.kind.clone(),
                name: i.name.clone(),
                crd: Some(i.crd.clone()),
                namespace: None,
                listed: true,
                app: is_app(i),
                ready: false,
                readable: true,
                provides: Vec::new(),
                slots: BTreeMap::new(),
            },
            None => unlisted[at].clone(),
        }
    };
    let uses = |at: &str| -> Vec<String> {
        listed
            .get(at)
            .map(|i| {
                i.dependencies
                    .iter()
                    .map(|d| target(namespace, d))
                    .collect()
            })
            .unwrap_or_default()
    };

    // Apps first, then each of the rest that nothing uses, then any left,
    // as in a cycle; each followed, breadth first, by what it uses.
    let used: BTreeSet<String> = instances
        .iter()
        .flat_map(|i| &i.dependencies)
        .map(|d| target(namespace, d))
        .collect();
    let at = |i: &Instance| id(namespace, &i.crd, &i.name);
    let apps: Vec<String> = instances.iter().filter(|i| is_app(i)).map(at).collect();
    let ordered = instances
        .iter()
        .filter(|i| !is_app(i) && !used.contains(&at(i)))
        .chain(instances.iter().filter(|i| !is_app(i)))
        .map(at);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut order: Vec<String> = Vec::new();
    // The apps start together, so each is seen before what any of them
    // uses; each of the rest starts alone.
    let starts = std::iter::once(apps).chain(ordered.map(|start| vec![start]));
    for start in starts {
        let mut queue: VecDeque<String> = VecDeque::new();
        for at in start {
            if seen.insert(at.clone()) {
                order.push(at.clone());
                queue.push_back(at);
            }
        }
        while let Some(at) = queue.pop_front() {
            for next in uses(&at) {
                if seen.insert(next.clone()) {
                    order.push(next.clone());
                    queue.push_back(next);
                }
            }
        }
    }

    let nodes: Vec<CanvasNode> = order.iter().map(|at| node(at)).collect();
    let edges = order
        .iter()
        .filter_map(|at| listed.get(at).map(|i| (at, i)))
        .flat_map(|(at, i)| {
            i.dependencies.iter().map(move |d| CanvasEdge {
                id: format!("{at}>{}/{}", d.slot, d.entry.as_deref().unwrap_or_default()),
                source: at.clone(),
                target: target(namespace, d),
                slot: d.slot.clone(),
                entry: d.entry.clone(),
                ready: d.ready,
            })
        })
        .collect();
    Canvas { nodes, edges }
}

/// `canvas` with what each node's template says: the contracts it
/// provides, and, for one of the namespace's instances, the slots it has.
/// A node's template is the one that generates its CRD, or its kind when
/// its CRD is not known.
pub fn with_templates<'a>(
    mut canvas: Canvas,
    templates: impl IntoIterator<Item = &'a ResourceTemplate>,
) -> Canvas {
    let templates: Vec<&ResourceTemplate> = templates.into_iter().collect();
    for node in &mut canvas.nodes {
        let Some(t) = templates.iter().find(|t| match &node.crd {
            Some(crd) => t.spec.crd.crd_name() == *crd,
            None => t.spec.crd.kind == node.kind,
        }) else {
            continue;
        };
        node.provides = t.spec.provides.clone();
        if node.listed {
            node.slots = crate::changes::slots(t);
        }
    }
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::State;

    fn uses(slot: &str, kind: &str, name: &str) -> Dependency {
        Dependency {
            slot: slot.into(),
            entry: None,
            kind: kind.into(),
            name: name.into(),
            namespace: None,
            crd: Some(format!("{}s.templates.example.com", kind.to_lowercase())),
            ready: true,
            readable: true,
        }
    }

    fn instance(kind: &str, name: &str, dependencies: Vec<Dependency>) -> Instance {
        Instance {
            name: name.into(),
            kind: kind.into(),
            crd: format!("{}s.templates.example.com", kind.to_lowercase()),
            template: kind.to_lowercase(),
            template_version: "1.2.0".into(),
            state: State::Ready,
            created: String::new(),
            generation: Some(1),
            observed_generation: Some(1),
            conditions: Vec::new(),
            objects: Vec::new(),
            outputs: Vec::new(),
            columns: Vec::new(),
            volumes: Vec::new(),
            volumes_denied: None,
            binding_secret: None,
            reveal: None,
            dependencies,
            grants: Vec::new(),
            claims: Vec::new(),
            grants_denied: None,
            claims_denied: None,
            workloads: Vec::new(),
            workloads_denied: Vec::new(),
            deletion_policy: None,
            used_by: Vec::new(),
            edit: None,
            delete: None,
            why: None,
        }
    }

    fn app(i: &Instance) -> bool {
        i.kind == "WebApp"
    }

    fn names(canvas: &Canvas) -> Vec<&str> {
        canvas.nodes.iter().map(|n| n.name.as_str()).collect()
    }

    #[test]
    fn each_instance_is_a_node_and_each_filled_slot_an_edge_labelled_with_the_slot() {
        let topic = Dependency {
            namespace: Some("data".into()),
            ready: false,
            readable: false,
            ..uses("events", "KafkaTopic", "orders-events")
        };
        let instances = [
            instance("Postgres", "orders-db", vec![]),
            instance(
                "WebApp",
                "shop",
                vec![uses("db", "Postgres", "orders-db"), topic],
            ),
        ];
        let canvas = graph("shop", &instances, app);
        assert_eq!(
            serde_json::to_value(&canvas).expect("json"),
            serde_json::json!({
                "nodes": [
                    {"id": "shop/webapps.templates.example.com/shop", "kind": "WebApp",
                     "name": "shop", "crd": "webapps.templates.example.com",
                     "listed": true, "app": true, "ready": false, "readable": true},
                    {"id": "shop/postgress.templates.example.com/orders-db", "kind": "Postgres",
                     "name": "orders-db", "crd": "postgress.templates.example.com",
                     "listed": true, "app": false, "ready": false, "readable": true},
                    {"id": "data/kafkatopics.templates.example.com/orders-events",
                     "kind": "KafkaTopic", "name": "orders-events",
                     "crd": "kafkatopics.templates.example.com", "namespace": "data",
                     "listed": false, "app": false, "ready": false, "readable": false},
                ],
                "edges": [
                    {"id": "shop/webapps.templates.example.com/shop>db/",
                     "source": "shop/webapps.templates.example.com/shop",
                     "target": "shop/postgress.templates.example.com/orders-db",
                     "slot": "db", "ready": true},
                    {"id": "shop/webapps.templates.example.com/shop>events/",
                     "source": "shop/webapps.templates.example.com/shop",
                     "target": "data/kafkatopics.templates.example.com/orders-events",
                     "slot": "events", "ready": false},
                ],
            })
        );
    }

    #[test]
    fn a_list_slot_has_an_edge_per_entry_and_a_resource_used_twice_one_node() {
        let entry = |e: &str, name: &str| Dependency {
            entry: Some(e.into()),
            ..uses("topics", "KafkaTopic", name)
        };
        let instances = [
            instance("KafkaTopic", "orders", vec![]),
            instance(
                "WebApp",
                "shop",
                vec![entry("orders", "orders"), entry("payments", "orders")],
            ),
            instance("WebApp", "worker", vec![entry("orders", "orders")]),
        ];
        let canvas = graph("shop", &instances, app);
        assert_eq!(names(&canvas), ["shop", "worker", "orders"]);
        let edges: Vec<(&str, &str, Option<&str>)> = canvas
            .edges
            .iter()
            .map(|e| (e.source.as_str(), e.slot.as_str(), e.entry.as_deref()))
            .collect();
        let shop = "shop/webapps.templates.example.com/shop";
        let worker = "shop/webapps.templates.example.com/worker";
        assert_eq!(
            edges,
            [
                (shop, "topics", Some("orders")),
                (shop, "topics", Some("payments")),
                (worker, "topics", Some("orders")),
            ]
        );
        let ids: BTreeSet<&str> = canvas.edges.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), 3, "each edge has an id of its own");
        assert!(
            canvas
                .edges
                .iter()
                .all(|e| e.target == "shop/kafkatopics.templates.example.com/orders"),
            "one node for the topic"
        );
    }

    #[test]
    fn the_apps_come_first_then_what_they_use_then_the_rest_each_before_what_it_uses() {
        let instances = [
            instance("Kafka", "events", vec![]),
            instance(
                "KafkaTopic",
                "audit",
                vec![uses("cluster", "Kafka", "events")],
            ),
            instance("Postgres", "orders-db", vec![]),
            instance("Postgres", "spare", vec![]),
            instance("WebApp", "shop", vec![uses("db", "Postgres", "orders-db")]),
            instance("WebApp", "admin", vec![uses("cache", "Valkey", "sessions")]),
        ];
        let canvas = graph("shop", &instances, app);
        assert_eq!(
            names(&canvas),
            [
                "shop",
                "admin",
                "orders-db",
                "sessions",
                "audit",
                "events",
                "spare"
            ]
        );
        // What fills a slot and is not listed is a node with what the
        // instance that uses it knows.
        let sessions = &canvas.nodes[3];
        assert!(!sessions.listed && sessions.ready && sessions.namespace.is_none());
    }

    #[test]
    fn a_resource_of_its_own_namespace_named_with_it_is_no_shared_node() {
        let named = Dependency {
            namespace: Some("shop".into()),
            ..uses("db", "Postgres", "orders-db")
        };
        let instances = [
            instance("WebApp", "shop", vec![named]),
            instance("Postgres", "orders-db", vec![]),
        ];
        let canvas = graph("shop", &instances, app);
        assert_eq!(names(&canvas), ["shop", "orders-db"]);
        assert!(
            canvas
                .nodes
                .iter()
                .all(|n| n.listed && n.namespace.is_none())
        );
    }

    #[test]
    fn a_granted_resource_two_apps_use_is_ready_only_when_both_their_claims_are() {
        let granted = |ready: bool| Dependency {
            namespace: Some("data".into()),
            ready,
            readable: !ready,
            ..uses("events", "KafkaTopic", "orders-events")
        };
        let node = |instances: &[Instance]| {
            graph("shop", instances, app)
                .nodes
                .into_iter()
                .find(|n| n.name == "orders-events")
                .expect("the granted node")
        };
        for (first, second) in [(true, false), (false, true)] {
            let n = node(&[
                instance("WebApp", "shop", vec![granted(first)]),
                instance("WebApp", "worker", vec![granted(second)]),
            ]);
            assert!(
                !n.ready,
                "one pending claim keeps it from ready, in either order"
            );
            assert!(n.readable, "readable when either use says so");
        }
        let n = node(&[
            instance("WebApp", "shop", vec![granted(true)]),
            instance("WebApp", "worker", vec![granted(true)]),
        ]);
        assert!(n.ready);
    }

    fn template(kind: &str, spec: serde_json::Value) -> ResourceTemplate {
        let mut spec = spec;
        spec["crd"] = serde_json::json!({
            "group": "templates.example.com", "kind": kind,
            "plural": format!("{}s", kind.to_lowercase()), "version": "v1",
        });
        spec["templateVersion"] = serde_json::json!("1.0.0");
        serde_json::from_value(serde_json::json!({
            "apiVersion": "appbahn.cloud/v1alpha1",
            "kind": "ResourceTemplate",
            "metadata": {"name": kind.to_lowercase()},
            "spec": spec,
        }))
        .expect("a template")
    }

    #[test]
    fn each_node_says_what_its_template_provides_and_an_instance_its_slots() {
        let granted = Dependency {
            namespace: Some("data".into()),
            ..uses("events", "KafkaTopic", "orders-events")
        };
        let instances = [
            instance("Postgres", "orders-db", vec![]),
            instance("Note", "spare", vec![]),
            instance(
                "WebApp",
                "shop",
                vec![uses("db", "Postgres", "orders-db"), granted],
            ),
        ];
        let templates = [
            template(
                "Postgres",
                serde_json::json!({"provides": ["postgresql/v1"]}),
            ),
            template(
                "KafkaTopic",
                serde_json::json!({
                    "provides": ["kafka-topic/v1"],
                    "requires": {"cluster": {"contract": "kafka/v1"}},
                }),
            ),
            template(
                "WebApp",
                serde_json::json!({"requires": {
                    "db": {"contract": "postgresql/v1"},
                    "events": {"contract": "kafka-topic/v1", "optional": true, "multiple": true},
                }}),
            ),
        ];
        let canvas = with_templates(graph("shop", &instances, app), &templates);
        let node = |name: &str| {
            let n = canvas
                .nodes
                .iter()
                .find(|n| n.name == name)
                .expect("the node");
            serde_json::to_value(n).expect("json")
        };
        let shop = node("shop");
        assert_eq!(shop.get("provides"), None, "an app provides nothing");
        assert_eq!(
            shop["slots"],
            serde_json::json!({
                "db": {"contract": "postgresql/v1", "optional": false, "multiple": false},
                "events": {"contract": "kafka-topic/v1", "optional": true, "multiple": true},
            })
        );
        assert_eq!(
            node("orders-db")["provides"],
            serde_json::json!(["postgresql/v1"])
        );
        let topic = node("orders-events");
        assert_eq!(topic["provides"], serde_json::json!(["kafka-topic/v1"]));
        assert_eq!(
            topic.get("slots"),
            None,
            "a resource of another namespace is not wired from here"
        );
        let spare = node("spare");
        assert_eq!(
            (spare.get("provides"), spare.get("slots")),
            (None, None),
            "a template the person may not see says nothing"
        );
    }

    #[test]
    fn an_empty_namespace_has_an_empty_canvas() {
        assert_eq!(graph("shop", &[], app), Canvas::default());
    }
}
