//! One object of an instance's tree as the API server holds it now, read as
//! the person: its live manifest, and, for an object AppBahn applied, what
//! it applied, so the two can be compared.
//!
//! AppBahn applies every object it renders with server-side apply, under
//! one field manager, and takes back any edit to the fields it sets. The
//! API server records which fields each manager set: AppBahn's are what
//! the template rendered, with the values it applied, as long as no one
//! took them over since. What AppBahn applied is the live object cut down
//! to those fields; what the live object holds beyond them, Kubernetes,
//! an operator or a person set.
//!
//! A Secret's values never leave the UI backend this way: each shows as
//! `••••`, and the annotation `kubectl apply` keeps a copy of them in is
//! dropped.

use appbahn_api::{FIELD_MANAGER, MANIFEST_ANNOTATION};
use serde::Serialize;
use serde_json::{Map, Value};
use utoipa::ToSchema;

/// One object as the API server holds it now, as the person may read it.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct ObjectManifest {
    /// The live object, without `metadata.managedFields`; a Secret's
    /// values as `••••`.
    #[schema(value_type = Object)]
    pub live: Value,
    /// For an object AppBahn applied from a manifest of the instance's
    /// template: the fields its field manager set, with their values now.
    #[schema(value_type = Option<Object>, required)]
    pub applied: Option<Value>,
}

/// What a masked value shows.
pub const MASK: &str = "••••";

/// The annotation `kubectl apply` keeps the applied object in.
const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";

/// The manifest of `object`, as the API server sent it.
pub fn manifest(mut object: Value) -> ObjectManifest {
    let secret = object["kind"] == "Secret" && object["apiVersion"] == "v1";
    if secret {
        mask(&mut object);
    }
    let fields = object["metadata"]
        .as_object_mut()
        .and_then(|m| m.remove("managedFields"))
        .unwrap_or(Value::Null);
    let rendered = object["metadata"]["annotations"][MANIFEST_ANNOTATION].is_string();
    let applied = rendered
        .then(|| applied_fields(&fields))
        .flatten()
        .map(|set| {
            let mut applied = project(&object, &set).unwrap_or(Value::Object(Map::new()));
            // What names the object, which an apply always sends.
            for key in ["apiVersion", "kind"] {
                applied[key] = object[key].clone();
            }
            for key in ["name", "namespace"] {
                if !object["metadata"][key].is_null() {
                    applied["metadata"][key] = object["metadata"][key].clone();
                }
            }
            applied
        });
    ObjectManifest {
        live: object,
        applied,
    }
}

/// Replaces each value of a Secret by the mask, and drops the copy of them
/// `kubectl apply` keeps.
fn mask(object: &mut Value) {
    for key in ["data", "stringData"] {
        if let Some(values) = object[key].as_object_mut() {
            for value in values.values_mut() {
                *value = Value::String(MASK.to_owned());
            }
        }
    }
    if let Some(annotations) = object["metadata"]["annotations"].as_object_mut() {
        annotations.remove(LAST_APPLIED);
    }
}

/// The fields AppBahn's field manager applied, merged over the entries it
/// has: none when it has applied none.
fn applied_fields(managed: &Value) -> Option<Map<String, Value>> {
    let mut set = Map::new();
    let mut any = false;
    for entry in managed.as_array().into_iter().flatten() {
        if entry["manager"] == FIELD_MANAGER
            && entry["operation"] == "Apply"
            && entry.get("subresource").is_none_or(Value::is_null)
            && let Some(fields) = entry["fieldsV1"].as_object()
        {
            merge(&mut set, fields);
            any = true;
        }
    }
    any.then_some(set)
}

fn merge(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (key, node) in from {
        match (into.get_mut(key), node.as_object()) {
            (Some(Value::Object(there)), Some(node)) => merge(there, node),
            _ => {
                into.insert(key.clone(), node.clone());
            }
        }
    }
}

/// The part of `value` the field set `set` holds, as the API server
/// records one: a tree whose keys name a field (`f:`), a list item by its
/// keys (`k:`), its value (`v:`) or its index (`i:`); an empty node holds
/// the whole value below it. None when the set holds nothing of it.
pub fn project(value: &Value, set: &Map<String, Value>) -> Option<Value> {
    let members: Vec<(&String, &Map<String, Value>)> = set
        .iter()
        .filter(|(key, _)| *key != ".")
        .filter_map(|(key, node)| node.as_object().map(|n| (key, n)))
        .collect();
    if members.is_empty() {
        return Some(value.clone());
    }
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, node) in members {
                let Some(field) = key.strip_prefix("f:") else {
                    continue;
                };
                if let Some(inner) = map.get(field).and_then(|v| project(v, node)) {
                    out.insert(field.to_owned(), inner);
                }
            }
            Some(Value::Object(out))
        }
        Value::Array(items) => {
            let mut out = Vec::new();
            for (index, item) in items.iter().enumerate() {
                let node = members
                    .iter()
                    .find_map(|(key, node)| item_matches(key, index, item).then_some(*node));
                if let Some(inner) = node.and_then(|n| project(item, n)) {
                    out.push(inner);
                }
            }
            Some(Value::Array(out))
        }
        other => Some(other.clone()),
    }
}

/// Whether the key `key` of a field set names the item `item` at `index`.
fn item_matches(key: &str, index: usize, item: &Value) -> bool {
    if let Some(keys) = key.strip_prefix("k:") {
        let Ok(Value::Object(keys)) = serde_json::from_str::<Value>(keys) else {
            return false;
        };
        keys.iter().all(|(k, v)| item.get(k) == Some(v))
    } else if let Some(value) = key.strip_prefix("v:") {
        serde_json::from_str::<Value>(value).is_ok_and(|v| v == *item)
    } else if let Some(i) = key.strip_prefix("i:") {
        i.parse::<usize>() == Ok(index)
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn deployment() -> Value {
        json!({
            "apiVersion": "apps/v1",
            "kind": "Deployment",
            "metadata": {
                "name": "shop",
                "namespace": "shop",
                "annotations": {
                    "appbahn.cloud/manifest": "app",
                    "deployment.kubernetes.io/revision": "1",
                },
                "managedFields": [
                    {
                        "manager": "appbahn",
                        "operation": "Apply",
                        "apiVersion": "apps/v1",
                        "fieldsType": "FieldsV1",
                        "fieldsV1": {
                            "f:metadata": {"f:annotations": {"f:appbahn.cloud/manifest": {}}},
                            "f:spec": {
                                "f:replicas": {},
                                "f:template": {"f:spec": {"f:containers": {
                                    "k:{\"name\":\"app\"}": {".": {}, "f:image": {}, "f:name": {}},
                                }}},
                            },
                        },
                    },
                    {
                        "manager": "kube-controller-manager",
                        "operation": "Update",
                        "subresource": "status",
                        "fieldsV1": {"f:status": {"f:replicas": {}}},
                    },
                    {
                        "manager": "kubectl-edit",
                        "operation": "Update",
                        "fieldsV1": {"f:spec": {"f:paused": {}}},
                    },
                ],
            },
            "spec": {
                "replicas": 3,
                "paused": true,
                "template": {"spec": {"containers": [
                    {"name": "app", "image": "pause", "imagePullPolicy": "IfNotPresent"},
                    {"name": "sidecar", "image": "other"},
                ]}},
            },
            "status": {"replicas": 3},
        })
    }

    #[test]
    fn what_appbahn_applied_is_the_live_object_cut_down_to_its_fields() {
        let m = manifest(deployment());
        assert!(m.live["metadata"].get("managedFields").is_none());
        assert_eq!(m.live["spec"]["paused"], true);
        assert_eq!(
            m.applied,
            Some(json!({
                "apiVersion": "apps/v1",
                "kind": "Deployment",
                "metadata": {
                    "name": "shop",
                    "namespace": "shop",
                    "annotations": {"appbahn.cloud/manifest": "app"},
                },
                "spec": {
                    "replicas": 3,
                    "template": {"spec": {"containers": [{"name": "app", "image": "pause"}]}},
                },
            }))
        );
    }

    #[test]
    fn an_object_appbahn_did_not_render_has_nothing_applied() {
        let mut pod = deployment();
        pod["metadata"]["annotations"] = json!({});
        assert_eq!(manifest(pod).applied, None);
        let mut unapplied = deployment();
        unapplied["metadata"]["managedFields"] = json!([]);
        assert_eq!(manifest(unapplied).applied, None);
    }

    #[test]
    fn a_secret_shows_its_keys_and_none_of_its_values() {
        let secret = json!({
            "apiVersion": "v1",
            "kind": "Secret",
            "metadata": {
                "name": "db",
                "annotations": {
                    "appbahn.cloud/manifest": "secret",
                    LAST_APPLIED: "{\"data\":{\"colour\":\"ZmlsbGVy\"}}",
                },
                "managedFields": [{
                    "manager": "appbahn", "operation": "Apply",
                    "fieldsV1": {"f:data": {"f:colour": {}}},
                }],
            },
            "data": {"colour": "ZmlsbGVy"},
            "stringData": {"shape": "round"},
        });
        let m = manifest(secret);
        let text = serde_json::to_string(&m).expect("json");
        assert!(!text.contains("ZmlsbGVy"), "{text}");
        assert!(!text.contains("round"), "{text}");
        assert_eq!(m.live["data"]["colour"], MASK);
        assert_eq!(m.applied.expect("applied")["data"]["colour"], MASK);
    }

    #[test]
    fn set_items_and_indexes_pick_their_items() {
        let value = json!(["a", "b", "c"]);
        let set: Map<String, Value> =
            serde_json::from_value(json!({"v:\"b\"": {}, "i:2": {}})).expect("set");
        assert_eq!(project(&value, &set), Some(json!(["b", "c"])));
    }
}
