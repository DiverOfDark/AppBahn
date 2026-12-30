//! AppBahn's templates without a cluster. [`check()`] decides whether a
//! `ResourceTemplate` is accepted, and [`check_contracts`] whether it has the
//! outputs its contracts require and reads only what its slots' contracts
//! give; a [`Renderer`] turns an instance of its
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

pub mod adopt;
pub mod check;
pub(crate) mod expr;
pub mod hints;
pub mod mapping;
pub mod names;
pub mod objects;
pub mod parameters;
pub mod path;
pub mod refs;
pub mod rejection;
pub mod render;
pub(crate) mod scope;
pub mod secrets;
pub mod slots;
pub mod storage;
pub mod tenancy;
pub(crate) mod tenant;

pub use check::{Checked, check};
pub use path::{FieldPath, Step};
pub use rejection::Rejection;
pub use render::{
    Applied, MAX_SECRETS, Problem, Read, Rendered, Renderer, Secrets, Unread, secure_random,
    with_secrets,
};
pub use secrets::{check_provides, secret_outputs};

use appbahn_api::{ContractSpec, ResourceTemplateSpec};
use serde_json::{Value, json};

/// Checks a template against the contracts it names, found with `find` by
/// `Contract` object name: those it provides, by [`check_provides`], and
/// those of its slots, by [`check::check_requires`], and the contract of
/// its tenancy the same way.
pub fn check_contracts<'c>(
    spec: &ResourceTemplateSpec,
    find: impl Fn(&str) -> Option<&'c ContractSpec>,
) -> Result<(), Rejection> {
    check_provides(spec, &find)?;
    check::check_requires(spec, &find)?;
    if let Some(tenancy) = tenant::spec(spec) {
        check_provides(&tenancy, &find).map_err(|r| tenant::within(spec, r))?;
        check::check_requires(&tenancy, &find).map_err(|r| tenant::within(spec, r))?;
    }
    Ok(())
}

/// The schema of a generated kind's spec: the template's checked
/// parameters, without its secret ones ([`parameters`]), and next to them the fields the platform reserves for its
/// own behaviour, with a field of `dependencies` per slot, and a `deletionPolicy` that keeps the data of a
/// stateful template by default.
/// The parameters' validation rules come along as they are; their
/// `x-appbahn-ref`, which a CRD's schema does not allow, does not.
pub fn spec_schema(parameters: &Value, template: &ResourceTemplateSpec) -> Value {
    let mut spec = parameters::crd_parameters(parameters);
    refs::strip(&mut spec);
    let reserved = json!({
        "deletionPolicy": {
            "type": "string",
            "enum": storage::deletion_policies(template),
            "default": storage::deletion_policy(template),
            "description": "What deleting the instance does to its data: Retain keeps it, Delete deletes it.",
        },
        "dependencies": slots::schema(&template.requires),
        "adopt": adopt::schema(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_without_parameters_gets_only_the_reserved_fields() {
        let template: ResourceTemplateSpec = serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Store", "plural": "stores", "version": "v1"},
            "templateVersion": "1.0.0",
        }))
        .expect("a template");
        let spec = spec_schema(&json!({"type": "object"}), &template);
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
