//! A namespace's instances, of every generated kind, with their state, as
//! one person may see them: an instance shows when the person may list its
//! kind in that namespace.

use appbahn_api::{OutputStatus, READY, RENDERED, RenderedObject, ResourceTemplate};
use kube::ResourceExt;
use kube::api::DynamicObject;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::access::Question;

/// What the instance list shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Instances {
    pub namespace: String,
    /// The namespaces the picker offers: every namespace, when the person
    /// may list them, else none.
    pub namespaces: Vec<String>,
    pub instances: Vec<Instance>,
    /// The permissions the person lacks to see some kinds here, such as
    /// `list stores.templates.example.com in shop`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
}

/// One instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub name: String,
    pub kind: String,
    /// The kind's CRD name, `<plural>.<group>`.
    pub crd: String,
    /// The template the kind comes from.
    pub template: String,
    /// The template version that last rendered it, empty until then.
    pub template_version: String,
    pub state: State,
    /// When it was created, in RFC 3339.
    pub created: String,
    /// Its `metadata.generation`; null when it has none.
    #[schema(required)]
    pub generation: Option<i64>,
    /// The generation the controller last reported on; null until then.
    #[schema(required)]
    pub observed_generation: Option<i64>,
    pub conditions: Vec<Condition>,
    /// The objects it rendered: kind, name, manifest id and, for a manifest
    /// with `forEach`, the key of the item.
    pub objects: Vec<RenderedObject>,
    /// Its outputs, with the values of those that are not secret.
    pub outputs: Vec<OutputStatus>,
    /// The Secret holding the outputs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding_secret: Option<String>,
    /// Whether the person may read the secret outputs, when it has some.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reveal: Option<Reveal>,
}

/// Whether the person may reveal an instance's secret outputs: read its
/// binding Secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Reveal {
    pub allowed: bool,
    /// The permission it takes, such as `get secrets/shop-db-toy-binding in shop`.
    pub permission: String,
}

/// A condition of an instance's status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Condition {
    #[serde(rename = "type")]
    pub type_: String,
    pub status: String,
    pub reason: String,
    pub message: String,
    pub last_transition_time: String,
}

/// Where an instance is, from its conditions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = InstanceState)]
pub enum State {
    /// `Ready` is true.
    Ready,
    /// Its objects are applied; `Ready` does not hold yet.
    Rendered,
    /// A manifest waits for a value that does not exist yet, or a CRD its
    /// template requires is not installed.
    Waiting,
    /// Rendering or applying failed.
    Failed,
    /// The controller has not reported on its current generation yet.
    Pending,
}

/// One generated kind the cache follows, and its instances.
pub struct Kind<'a> {
    /// `<plural>.<group>`.
    pub crd: &'a str,
    pub template: Option<&'a ResourceTemplate>,
    pub instances: Vec<std::sync::Arc<DynamicObject>>,
}

/// The question that decides whether a person sees a kind's instances in a
/// namespace.
pub fn question(crd: &str, namespace: &str) -> Question {
    let (plural, group) = crd.split_once('.').unwrap_or((crd, ""));
    let mut q = Question::cluster("list", group, plural);
    q.namespace = namespace.to_owned();
    q
}

/// The question that decides whether a person may reveal an instance's
/// secret outputs: reading its binding Secret.
pub fn reveal_question(namespace: &str, binding_secret: &str) -> Question {
    Question::object("get", "", "secrets", namespace, binding_secret)
}

/// The question that decides whether the picker lists every namespace.
pub fn namespaces_question() -> Question {
    Question::cluster("list", "", "namespaces")
}

/// The instances of `kinds` in `namespace`.
pub fn list<'a>(namespace: &str, kinds: impl IntoIterator<Item = Kind<'a>>) -> Vec<Instance> {
    let mut out: Vec<Instance> = kinds
        .into_iter()
        .flat_map(|kind| {
            kind.instances
                .iter()
                .filter(|i| i.namespace().as_deref() == Some(namespace))
                .map(|i| instance(&kind, i))
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort_by(|a, b| (&a.kind, &a.name).cmp(&(&b.kind, &b.name)));
    out
}

fn instance(kind: &Kind<'_>, object: &DynamicObject) -> Instance {
    let status = object.data.get("status").cloned().unwrap_or(Value::Null);
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let conditions: Vec<Condition> = status["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| Condition {
            type_: text(&c["type"]),
            status: text(&c["status"]),
            reason: text(&c["reason"]),
            message: text(&c["message"]),
            last_transition_time: text(&c["lastTransitionTime"]),
        })
        .collect();
    let generation = object.metadata.generation;
    let observed_generation = status["observedGeneration"].as_i64();
    let current = observed_generation.is_some() && observed_generation >= generation;
    let find = |t: &str| conditions.iter().find(|c| c.type_ == t);
    let state = match (current, find(RENDERED), find(READY)) {
        (false, _, _) => State::Pending,
        (_, _, Some(r)) if r.status == "True" => State::Ready,
        (_, Some(r), _) if r.status == "True" => State::Rendered,
        (_, Some(r), _) if r.reason == "WaitingForValue" || r.reason == "RequirementsNotMet" => {
            State::Waiting
        }
        (_, Some(r), _) if r.status == "False" => State::Failed,
        _ => State::Pending,
    };
    let template = match status["template"].as_str() {
        Some(t) => t.to_owned(),
        None => kind.template.map(|t| t.name_any()).unwrap_or_default(),
    };
    Instance {
        name: object.name_any(),
        kind: object
            .types
            .as_ref()
            .map(|t| t.kind.clone())
            .or_else(|| kind.template.map(|t| t.spec.crd.kind.clone()))
            .unwrap_or_default(),
        crd: kind.crd.to_owned(),
        template,
        template_version: text(&status["templateVersion"]),
        state,
        created: object
            .metadata
            .creation_timestamp
            .as_ref()
            .map(|t| t.0.to_string())
            .unwrap_or_default(),
        generation,
        observed_generation,
        conditions,
        objects: RenderedObject::from_status(&status),
        outputs: OutputStatus::from_status(&status),
        binding_secret: status["bindingSecret"].as_str().map(str::to_owned),
        reveal: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    fn object(name: &str, namespace: &str, generation: i64, status: Value) -> Arc<DynamicObject> {
        Arc::new(
            serde_json::from_value(json!({
                "apiVersion": "templates.example.com/v1",
                "kind": "Store",
                "metadata": {
                    "name": name, "namespace": namespace, "generation": generation,
                    "creationTimestamp": "2026-12-06T10:00:00Z",
                },
                "spec": {},
                "status": status,
            }))
            .expect("an object"),
        )
    }

    fn conditions(rendered: (&str, &str), ready: &str) -> Value {
        json!([
            {"type": "Rendered", "status": rendered.0, "reason": rendered.1, "message": "m", "lastTransitionTime": "2026-12-06T10:00:01Z"},
            {"type": "Ready", "status": ready, "reason": "r", "message": "", "lastTransitionTime": "2026-12-06T10:00:01Z"},
        ])
    }

    #[test]
    fn the_state_follows_the_conditions_of_the_current_generation() {
        let status = |generation: i64, rendered: (&str, &str), ready: &str| {
            json!({"observedGeneration": generation, "template": "store", "templateVersion": "1.0.0",
                   "conditions": conditions(rendered, ready)})
        };
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![
                object("a", "shop", 1, status(1, ("True", "Rendered"), "True")),
                object("b", "shop", 1, status(1, ("True", "Rendered"), "False")),
                object(
                    "c",
                    "shop",
                    1,
                    status(1, ("False", "WaitingForValue"), "False"),
                ),
                object(
                    "d",
                    "shop",
                    1,
                    status(1, ("False", "RenderFailed"), "False"),
                ),
                object("e", "shop", 2, status(1, ("True", "Rendered"), "True")),
                object("f", "shop", 1, json!({})),
                object("g", "other", 1, status(1, ("True", "Rendered"), "True")),
                object(
                    "h",
                    "shop",
                    1,
                    status(1, ("False", "RequirementsNotMet"), "False"),
                ),
            ],
        };
        let list = list("shop", [kind]);
        let states: Vec<_> = list.iter().map(|i| (i.name.as_str(), i.state)).collect();
        assert_eq!(
            states,
            [
                ("a", State::Ready),
                ("b", State::Rendered),
                ("c", State::Waiting),
                ("d", State::Failed),
                ("e", State::Pending),
                ("f", State::Pending),
                ("h", State::Waiting),
            ]
        );
        assert_eq!(list[0].kind, "Store");
        assert_eq!(list[0].template, "store");
        assert_eq!(list[0].template_version, "1.0.0");
        assert_eq!(list[0].created, "2026-12-06T10:00:00Z");
        assert_eq!(list[0].conditions.len(), 2);
    }

    #[test]
    fn an_instance_lists_the_objects_its_status_names() {
        let mut status = json!({"observedGeneration": 1, "conditions": conditions(("True", "Rendered"), "True")});
        status["objects"] = json!([
            {"apiVersion": "v1", "kind": "ConfigMap", "name": "shop-orders", "manifest": "topics", "key": "orders"},
            {"apiVersion": "v1", "kind": "ConfigMap", "name": "shop-index", "manifest": "index"},
            {"kind": "unreadable"},
        ]);
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("a", "shop", 1, status)],
        };
        let list = list("shop", [kind]);
        assert_eq!(
            serde_json::to_value(&list[0].objects).expect("json"),
            json!([
                {"apiVersion": "v1", "kind": "ConfigMap", "name": "shop-orders", "manifest": "topics", "key": "orders"},
                {"apiVersion": "v1", "kind": "ConfigMap", "name": "shop-index", "manifest": "index"},
            ])
        );
    }

    #[test]
    fn an_instance_lists_its_outputs_without_secret_values() {
        let mut status = json!({"observedGeneration": 1, "conditions": conditions(("True", "Rendered"), "True")});
        status["bindingSecret"] = json!("a-toy-binding");
        status["outputs"] = json!([
            {"name": "host", "secret": false, "value": "a-server"},
            {"name": "password", "secret": true},
        ]);
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("a", "shop", 1, status)],
        };
        let list = list("shop", [kind]);
        assert_eq!(list[0].binding_secret.as_deref(), Some("a-toy-binding"));
        assert_eq!(
            serde_json::to_value(&list[0].outputs).expect("json"),
            json!([
                {"name": "host", "secret": false, "value": "a-server"},
                {"name": "password", "secret": true},
            ])
        );
        assert_eq!(
            reveal_question("shop", "a-toy-binding").permission(),
            "get secrets/a-toy-binding in shop"
        );
    }

    #[test]
    fn a_kind_is_shown_to_whoever_may_list_it_in_the_namespace() {
        assert_eq!(
            question("stores.templates.example.com", "shop").permission(),
            "list stores.templates.example.com in shop"
        );
        assert_eq!(namespaces_question().permission(), "list namespaces");
    }
}
