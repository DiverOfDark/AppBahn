//! AppBahn's templates without a cluster. [`check()`] decides whether a
//! `ResourceTemplate` is accepted, and [`check_provides`] whether it has the
//! outputs its contracts require; a [`Renderer`] turns an instance of its
//! kind into the objects to apply, in the order their references ask, and
//! into its outputs, with CEL as the only language. All are pure: the
//! controller calls them with what it reads from the API server, and a
//! command line can call them with files.
//!
//! ```
//! use std::collections::BTreeMap;
//! use appbahn_api::ResourceTemplateSpec;
//! use appbahn_template::Renderer;
//! use serde_json::json;
//!
//! let template: ResourceTemplateSpec = serde_json::from_value(json!({
//!     "crd": {"group": "templates.example.com", "kind": "Store", "plural": "stores", "version": "v1"},
//!     "templateVersion": "1.0.0",
//!     "parameters": {"type": "object", "properties": {"size": {"type": "string"}}},
//!     "manifests": [{"id": "config", "template": {
//!         "apiVersion": "v1", "kind": "ConfigMap",
//!         "metadata": {"name": "${resource.metadata.name}"},
//!         "data": {"size": "${params.size}"},
//!     }}],
//! }))?;
//! let renderer = Renderer::new(&template)?;
//! let instance = json!({"metadata": {"name": "orders"}, "spec": {"size": "large"}});
//! let objects = renderer.render_manifest("config", &instance, &BTreeMap::new())?;
//! assert_eq!(objects[0].object["data"]["size"], "large");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod check;
pub mod names;
pub mod objects;
pub mod path;
pub mod render;
pub mod secrets;

pub use check::{Checked, Rejection, check};
pub use path::{FieldPath, Step};
pub use render::{
    MAX_SECRETS, Plan, Problem, Read, Rendered, Renderer, Secrets, Unread, with_secrets,
};
pub use secrets::{SECRET_FUNCTION, check_provides, secret_outputs};

use serde_json::{Value, json};

/// The schema of a generated kind's spec: the parameters, and next to them
/// the fields the platform reserves for its own behaviour.
pub fn spec_schema(parameters: &Value) -> Value {
    let mut spec = parameters.clone();
    let reserved = json!({
        "deletionPolicy": {
            "type": "string",
            "enum": ["Delete", "Retain"],
            "description": "What happens to the instance's data when it is deleted.",
        },
        "dependencies": {
            "x-kubernetes-preserve-unknown-fields": true,
            "description": "The resources this instance uses.",
        },
        "adopt": {
            "type": "object",
            "x-kubernetes-preserve-unknown-fields": true,
            "description": "Retained data to restore from instead of starting empty.",
        },
        "migrateFrom": {
            "type": "object",
            "x-kubernetes-preserve-unknown-fields": true,
            "description": "The instance this one takes over from.",
        },
    });
    if let (Some(spec), Value::Object(reserved)) = (spec.as_object_mut(), reserved) {
        let props = spec.entry("properties").or_insert_with(|| json!({}));
        if let Some(props) = props.as_object_mut() {
            props.extend(reserved);
        }
    }
    spec
}

/// Sets the defaults of a structural schema in `value`, as the API server
/// does with an object it stores or reads: a field the object lacks, or has
/// as null where the schema does not allow null, gets its schema's default,
/// and so on into objects, list items and map values.
pub fn apply_defaults(schema: &Value, value: &mut Value) {
    match value {
        Value::Object(map) => {
            if let Some(Value::Object(props)) = schema.get("properties") {
                for (name, prop) in props {
                    let nullable = prop.get("nullable") == Some(&Value::Bool(true));
                    let unset = map.get(name).is_none_or(|v| v.is_null() && !nullable);
                    if unset && let Some(default) = prop.get("default") {
                        map.insert(name.clone(), default.clone());
                    }
                    if let Some(child) = map.get_mut(name) {
                        apply_defaults(prop, child);
                    }
                }
            } else if let Some(extra @ Value::Object(_)) = schema.get("additionalProperties") {
                for child in map.values_mut() {
                    apply_defaults(extra, child);
                }
            }
        }
        Value::Array(items) => {
            if let Some(item) = schema.get("items") {
                for child in items {
                    apply_defaults(item, child);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_fill_missing_fields_in_objects_lists_and_maps() {
        let schema = json!({"type": "object", "properties": {
            "size": {"type": "string", "default": "small"},
            "note": {"type": "string", "nullable": true, "default": "x"},
            "topics": {"type": "array", "default": [], "items": {"type": "object", "properties": {
                "partitions": {"type": "integer", "default": 1},
            }}},
            "labels": {"type": "object", "additionalProperties": {"type": "object", "properties": {
                "on": {"type": "boolean", "default": true},
            }}},
        }});
        let mut value = json!({"note": null, "topics": [{"name": "a"}, {"name": "b", "partitions": 3}], "labels": {"x": {}}});
        apply_defaults(&schema, &mut value);
        assert_eq!(
            value,
            json!({
                "size": "small",
                "note": null,
                "topics": [{"name": "a", "partitions": 1}, {"name": "b", "partitions": 3}],
                "labels": {"x": {"on": true}},
            })
        );
        let mut empty = json!({});
        apply_defaults(&schema, &mut empty);
        assert_eq!(empty["topics"], json!([]));
    }

    #[test]
    fn a_template_without_parameters_gets_only_the_reserved_fields() {
        let spec = spec_schema(&json!({"type": "object"}));
        let names: Vec<_> = spec["properties"]
            .as_object()
            .expect("properties")
            .keys()
            .cloned()
            .collect();
        assert_eq!(
            names,
            ["adopt", "deletionPolicy", "dependencies", "migrateFrom"]
        );
    }
}
