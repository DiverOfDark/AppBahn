//! Where the canvas's nodes stand: one ConfigMap per namespace,
//! `appbahn-canvas-layout`, each of its keys a node and its value the node's
//! position, `x,y`. It is never in Git and never on the instances, so a
//! GitOps tool syncing them never sees it. People write it with their own
//! RBAC, each move a merge patch of the keys it changes only, which the API
//! server lays over the ConfigMap as it is then: two people moving two nodes
//! at once both keep their move, and of two moves of one node the later one
//! stands. The UI reads it, through the shared cache, by its name only.

use std::collections::{BTreeMap, BTreeSet};

use k8s_openapi::api::core::v1::ConfigMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::ToSchema;

use crate::access::Action;
use crate::access::Question;
use crate::canvas::Canvas;

/// The ConfigMap's name, the same in every namespace.
pub const NAME: &str = appbahn_api::CANVAS_LAYOUT;

/// A node's position on the canvas, its top left corner, in the canvas's
/// pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NodePosition {
    pub x: i64,
    pub y: i64,
}

/// The saved layout of a namespace's canvas, as the person sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct CanvasLayout {
    /// The saved position of each node of the canvas that has one, by the
    /// node's id; a position saved for a node not on the canvas is left out.
    pub positions: BTreeMap<String, NodePosition>,
    /// Whether the person may save the layout: `patch` the ConfigMap, or
    /// `create` it when there is none yet.
    pub save: Action,
}

/// The positions the person moved, to save.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, ToSchema)]
pub struct MovedNodes {
    /// The namespace whose canvas it is.
    pub namespace: String,
    /// Each node moved, by its id, with where it stands now.
    pub positions: BTreeMap<String, NodePosition>,
}

/// The ConfigMap's key of a node: its id, whose `/`s a key may not hold
/// written as `_`, which no namespace, kind, CRD or name holds.
pub fn key(node: &str) -> String {
    node.replace('/', "_")
}

/// The node a key of the ConfigMap is of.
pub fn node(key: &str) -> String {
    key.replace('_', "/")
}

/// A position as the ConfigMap holds it.
pub fn value(p: NodePosition) -> String {
    format!("{},{}", p.x, p.y)
}

fn parse(value: &str) -> Option<NodePosition> {
    let (x, y) = value.split_once(',')?;
    Some(NodePosition {
        x: x.trim().parse().ok()?,
        y: y.trim().parse().ok()?,
    })
}

/// Every position the ConfigMap holds, by node, but the values that are
/// not positions.
pub fn saved(map: Option<&ConfigMap>) -> BTreeMap<String, NodePosition> {
    map.and_then(|m| m.data.as_ref())
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((node(k), parse(v)?)))
        .collect()
}

/// The saved positions of the nodes on `canvas`: one saved for a node that
/// is not there, gone or unseen by the person, is left out.
pub fn positions(map: Option<&ConfigMap>, canvas: &Canvas) -> BTreeMap<String, NodePosition> {
    let on: BTreeSet<&str> = canvas.nodes.iter().map(|n| n.id.as_str()).collect();
    saved(map)
        .into_iter()
        .filter(|(id, _)| on.contains(id.as_str()))
        .collect()
}

/// The `data` a save writes: the position of each node moved, and `null`
/// for each key of the ConfigMap now whose node is not among `live`, the
/// nodes of the namespace's whole canvas, so a node gone leaves no position
/// behind once anyone moves another.
pub fn data(
    map: Option<&ConfigMap>,
    moved: &BTreeMap<String, NodePosition>,
    live: &BTreeSet<String>,
) -> Map<String, Value> {
    let mut data = Map::new();
    for k in map
        .and_then(|m| m.data.as_ref())
        .into_iter()
        .flatten()
        .map(|(k, _)| k)
    {
        if !live.contains(&node(k)) {
            data.insert(k.clone(), Value::Null);
        }
    }
    for (id, p) in moved {
        data.insert(key(id), json!(value(*p)));
    }
    data
}

/// The question that decides whether the person sees the saved layout.
pub fn read_question(namespace: &str) -> Question {
    Question::object("get", "", "configmaps", namespace, NAME)
}

/// The question that decides whether the person may save the layout: patch
/// the ConfigMap when there is one, else create it.
pub fn save_question(namespace: &str, exists: bool) -> Question {
    if exists {
        Question::object("patch", "", "configmaps", namespace, NAME)
    } else {
        Question::object("create", "", "configmaps", namespace, "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::CanvasNode;
    use kube::api::ObjectMeta;

    fn map(data: &[(&str, &str)]) -> ConfigMap {
        ConfigMap {
            metadata: ObjectMeta {
                name: Some(NAME.to_owned()),
                ..ObjectMeta::default()
            },
            data: Some(
                data.iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect(),
            ),
            ..ConfigMap::default()
        }
    }

    fn canvas(ids: &[&str]) -> Canvas {
        Canvas {
            nodes: ids
                .iter()
                .map(|id| CanvasNode {
                    id: (*id).to_owned(),
                    kind: "Db".to_owned(),
                    name: id.rsplit('/').next().unwrap_or_default().to_owned(),
                    crd: None,
                    namespace: None,
                    listed: true,
                    app: false,
                    ready: true,
                    readable: true,
                    provides: Vec::new(),
                    slots: BTreeMap::new(),
                })
                .collect(),
            edges: Vec::new(),
        }
    }

    #[test]
    fn a_key_is_the_node_id_without_slashes_and_back() {
        let id = "shop/dbs.templates.appbahn.cloud/orders-db";
        assert_eq!(key(id), "shop_dbs.templates.appbahn.cloud_orders-db");
        assert_eq!(node(&key(id)), id);
        assert_eq!(
            node(&key("data/Topic/orders-events")),
            "data/Topic/orders-events"
        );
    }

    #[test]
    fn the_layout_holds_the_positions_of_the_nodes_on_the_canvas_only() {
        let saved = map(&[
            ("shop_dbs.x_orders-db", "120,-40"),
            ("shop_apps.x_gone", "0,0"),
            ("shop_apps.x_shop", "not a position"),
        ]);
        let on = canvas(&["shop/apps.x/shop", "shop/dbs.x/orders-db"]);
        assert_eq!(
            positions(Some(&saved), &on),
            BTreeMap::from([(
                "shop/dbs.x/orders-db".to_owned(),
                NodePosition { x: 120, y: -40 }
            )])
        );
        assert_eq!(positions(None, &on), BTreeMap::new());
    }

    #[test]
    fn a_save_writes_the_nodes_moved_and_drops_the_positions_of_nodes_gone() {
        let saved = map(&[("shop_dbs.x_orders-db", "1,2"), ("shop_apps.x_gone", "0,0")]);
        let live = BTreeSet::from([
            "shop/dbs.x/orders-db".to_owned(),
            "shop/apps.x/shop".to_owned(),
        ]);
        let moved = BTreeMap::from([(
            "shop/apps.x/shop".to_owned(),
            NodePosition { x: 300, y: 12 },
        )]);
        assert_eq!(
            Value::Object(data(Some(&saved), &moved, &live)),
            json!({"shop_apps.x_gone": null, "shop_apps.x_shop": "300,12"})
        );
        // With no ConfigMap yet, only the move.
        assert_eq!(
            Value::Object(data(None, &moved, &live)),
            json!({"shop_apps.x_shop": "300,12"})
        );
    }

    #[test]
    fn the_questions_name_the_configmap() {
        assert_eq!(
            read_question("shop").permission(),
            "get configmaps/appbahn-canvas-layout in shop"
        );
        assert_eq!(
            save_question("shop", true).permission(),
            "patch configmaps/appbahn-canvas-layout in shop"
        );
        assert_eq!(
            save_question("shop", false).permission(),
            "create configmaps in shop"
        );
    }
}
