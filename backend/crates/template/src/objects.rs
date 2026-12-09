//! Objects as AppBahn applies them. A rendered object goes into its
//! instance's namespace, owned by the instance so garbage collection removes
//! them together, labelled with the template it came from and annotated with
//! its manifest, and the key of its item for a manifest with `forEach`. The
//! binding Secret of each contract a template provides holds the outputs and
//! the contract's name, in the layout of servicebinding.io.

use std::collections::BTreeMap;

use appbahn_api::{
    CONTRACT_ANNOTATION, KEY_ANNOTATION, MANAGED_BY, MANAGER, MANIFEST_ANNOTATION, RenderedObject,
    TEMPLATE_LABEL,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::Rendered;

/// The labels of every object generated for a template.
pub fn labels(template: &str) -> Value {
    json!({MANAGED_BY: MANAGER, TEMPLATE_LABEL: template})
}

/// The owner reference of the objects an instance renders: the instance,
/// as their controller. The instance is JSON with its `apiVersion`, `kind`
/// and `metadata`; one that was never created has no uid, and neither has
/// its owner reference.
pub fn owner(instance: &Value) -> Value {
    let mut owner = json!({
        "apiVersion": instance["apiVersion"],
        "kind": instance["kind"],
        "name": instance["metadata"]["name"],
        "controller": true,
        "blockOwnerDeletion": true,
    });
    if let Some(uid) = instance["metadata"]["uid"].as_str() {
        owner["uid"] = json!(uid);
    }
    owner
}

/// The annotations of a rendered object: its manifest, and the key of its
/// item, removed when it has none.
pub fn annotations(rendered: &Rendered) -> [(&'static str, Option<String>); 2] {
    [
        (MANIFEST_ANNOTATION, Some(rendered.id.clone())),
        (KEY_ANNOTATION, rendered.key.clone()),
    ]
}

/// The annotations of a binding Secret: the contract it was written for,
/// such as `postgresql/v1`.
pub fn binding_annotations(contract: &str) -> [(&'static str, Option<String>); 1] {
    [(CONTRACT_ANNOTATION, Some(contract.to_owned()))]
}

/// The object to apply into `namespace`: owned by `owner`, labelled with
/// the template's name, with the annotations `set`, or removed where `None`.
/// An object rendered into another namespace is refused, with why.
pub fn prepare(
    object: &Value,
    namespace: &str,
    owner: &Value,
    template: &str,
    set: &[(&str, Option<String>)],
) -> Result<Value, String> {
    let mut object = object.clone();
    let what = format!(
        "{} {}",
        object["kind"].as_str().unwrap_or_default(),
        object["metadata"]["name"].as_str().unwrap_or_default()
    );
    match object["metadata"]["namespace"].as_str() {
        Some(ns) if ns != namespace => {
            return Err(format!(
                "{what} is rendered into the namespace {ns}; a template renders into its instance's namespace, {namespace}"
            ));
        }
        _ => {}
    }
    object["metadata"]["namespace"] = json!(namespace);
    object["metadata"]["ownerReferences"] = json!([owner]);
    let meta_labels = &mut object["metadata"]["labels"];
    if !meta_labels.is_object() {
        *meta_labels = json!({});
    }
    if let (Some(map), Value::Object(ours)) = (meta_labels.as_object_mut(), labels(template)) {
        map.extend(ours);
    }
    let annotations = &mut object["metadata"]["annotations"];
    if !annotations.is_object() {
        *annotations = json!({});
    }
    if let Some(map) = annotations.as_object_mut() {
        for (key, value) in set {
            match value {
                Some(v) => map.insert((*key).to_owned(), json!(v)),
                None => map.remove(*key),
            };
        }
    }
    Ok(object)
}

/// The binding Secret `name` for a contract: one key per output and the
/// contract's name as `type`, in the layout of servicebinding.io.
pub fn binding_secret(name: &str, contract: &str, outputs: &BTreeMap<String, String>) -> Value {
    let mut data: BTreeMap<&str, String> = outputs
        .iter()
        .map(|(k, v)| (k.as_str(), STANDARD.encode(v)))
        .collect();
    data.insert("type", STANDARD.encode(contract));
    json!({
        "apiVersion": "v1",
        "kind": "Secret",
        "metadata": {"name": name},
        "type": format!("servicebinding.io/{contract}"),
        "data": data,
    })
}

/// How the status lists a rendered object.
pub fn entry(rendered: &Rendered) -> RenderedObject {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    RenderedObject {
        api_version: text(&rendered.object["apiVersion"]),
        kind: text(&rendered.object["kind"]),
        name: text(&rendered.object["metadata"]["name"]),
        manifest: rendered.id.clone(),
        key: rendered.key.clone(),
    }
}

/// Who renders an object: `manifest "topics"`, with the key of its item.
fn source(entry: &RenderedObject) -> String {
    match &entry.key {
        Some(key) => format!("manifest {:?} for the key {key:?}", entry.manifest),
        None => format!("manifest {:?}", entry.manifest),
    }
}

/// Why these objects cannot be applied with the ones applied before them:
/// two render the same object.
pub fn clash(entries: &[RenderedObject], applied: &[RenderedObject]) -> Option<String> {
    entries.iter().enumerate().find_map(|(i, e)| {
        let other = applied
            .iter()
            .chain(&entries[..i])
            .find(|a| a.same_object(e))?;
        Some(format!(
            "{} renders {} {}, which {} renders too; each object needs a name of its own",
            source(e),
            e.kind,
            e.name,
            source(other)
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(key: Option<&str>) -> Rendered {
        Rendered {
            id: "config".into(),
            object: json!({
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "orders", "labels": {"team": "shop"}},
            }),
            yields: Vec::new(),
            key: key.map(str::to_owned),
            secret: false,
        }
    }

    #[test]
    fn an_object_is_owned_labelled_and_annotated_in_the_instance_namespace() {
        let instance = json!({
            "apiVersion": "t.example.com/v1", "kind": "Store",
            "metadata": {"name": "orders", "namespace": "shop", "uid": "u-1"},
        });
        let object = rendered(Some("a"));
        let prepared = prepare(
            &object.object,
            "shop",
            &owner(&instance),
            "store",
            &annotations(&object),
        )
        .expect("prepared");
        assert_eq!(prepared["metadata"]["namespace"], "shop");
        assert_eq!(
            prepared["metadata"]["ownerReferences"],
            json!([{"apiVersion": "t.example.com/v1", "kind": "Store", "name": "orders",
                    "uid": "u-1", "controller": true, "blockOwnerDeletion": true}])
        );
        assert_eq!(
            prepared["metadata"]["labels"],
            json!({"team": "shop", MANAGED_BY: MANAGER, TEMPLATE_LABEL: "store"})
        );
        assert_eq!(
            prepared["metadata"]["annotations"],
            json!({MANIFEST_ANNOTATION: "config", KEY_ANNOTATION: "a"})
        );
    }

    #[test]
    fn an_instance_never_created_owns_its_objects_without_a_uid() {
        let instance = json!({"apiVersion": "t.example.com/v1", "kind": "Store", "metadata": {"name": "orders"}});
        assert!(owner(&instance).get("uid").is_none());
    }

    #[test]
    fn an_object_rendered_into_another_namespace_is_refused() {
        let object = json!({"kind": "ConfigMap", "metadata": {"name": "x", "namespace": "other"}});
        let refused = prepare(&object, "shop", &json!({}), "store", &[]).expect_err("refused");
        assert!(refused.contains("namespace other"), "{refused}");
    }

    #[test]
    fn a_binding_secret_holds_the_outputs_and_the_contract_as_type() {
        let outputs = BTreeMap::from([("host".to_owned(), "db".to_owned())]);
        let secret = binding_secret("orders-toy-binding", "toy", &outputs);
        assert_eq!(secret["type"], "servicebinding.io/toy");
        assert_eq!(secret["data"], json!({"host": "ZGI=", "type": "dG95"}));
    }
}
