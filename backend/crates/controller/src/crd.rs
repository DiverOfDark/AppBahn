//! The CRD a template generates: one namespaced kind whose spec is the
//! template's parameters plus the fields the platform reserves, among them
//! `dependencies` with a field per slot, with the status every generated
//! kind shares, and the printer columns of every kind with the template's
//! own between Ready and Age.

use appbahn_api::{
    CATEGORY, GENERATED_FROM, MANAGED_BY, MANAGER, ResourceTemplateSpec, generated_status_schema,
};
use appbahn_template::objects::labels;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::{
    CustomResourceDefinition, CustomResourceDefinitionSpec,
};
use kube::ResourceExt;
use serde_json::{Value, json};

/// What a generated CRD was last generated from, by [`GENERATED_FROM`].
pub fn generated_from(crd: &CustomResourceDefinition) -> Option<Value> {
    let text = crd.metadata.annotations.as_ref()?.get(GENERATED_FROM)?;
    serde_json::from_str(text).ok()
}

/// Whether a CRD is one AppBahn generated: it carries the managed-by label,
/// or AppBahn's field manager wrote to it, which survives an edit to the
/// labels.
pub fn is_generated(crd: &CustomResourceDefinition) -> bool {
    crd.labels().get(MANAGED_BY).is_some_and(|v| v == MANAGER)
        || crd
            .metadata
            .managed_fields
            .iter()
            .flatten()
            .any(|f| f.manager.as_deref() == Some(appbahn_api::FIELD_MANAGER))
}

/// The CRD generated for the template `name` with these checked parameters.
pub fn generated(
    name: &str,
    spec: &ResourceTemplateSpec,
    parameters: &Value,
) -> CustomResourceDefinition {
    let crd = &spec.crd;
    let mut columns = vec![
        json!({"name": "Template", "type": "string", "jsonPath": ".status.template"}),
        json!({"name": "Version", "type": "string", "jsonPath": ".status.templateVersion"}),
        json!({"name": "Ready", "type": "string", "jsonPath": ".status.conditions[?(@.type==\"Ready\")].status"}),
    ];
    for column in spec.ui.iter().flat_map(|ui| &ui.columns) {
        // The check accepted only columns of one plain parameter.
        if let (Some(path), Ok(type_)) = (
            column.json_path(),
            appbahn_template::hints::column_type(column, parameters),
        ) {
            columns.push(json!({"name": column.name.trim(), "type": type_, "jsonPath": path}));
        }
    }
    columns.push(json!({"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"}));
    let value = json!({
        "apiVersion": "apiextensions.k8s.io/v1",
        "kind": "CustomResourceDefinition",
        "metadata": {
            "name": crd.crd_name(),
            "labels": labels(name),
            "annotations": {GENERATED_FROM: serde_json::to_string(&json!({
                "kind": crd.kind,
                "version": crd.version,
                "parameters": parameters,
            })).unwrap_or_default()},
        },
        "spec": {
            "group": crd.group,
            "scope": "Namespaced",
            "names": {
                "kind": crd.kind,
                "listKind": format!("{}List", crd.kind),
                "plural": crd.plural,
                "singular": crd.kind.to_ascii_lowercase(),
                "categories": [CATEGORY],
            },
            "versions": [{
                "name": crd.version,
                "served": true,
                "storage": true,
                "subresources": {"status": {}},
                "additionalPrinterColumns": columns,
                "schema": {"openAPIV3Schema": {
                    "type": "object",
                    "description": format!("An instance of the template {name}."),
                    "x-kubernetes-validations": [{
                        "rule": format!("self.metadata.name.size() <= {}", appbahn_template::names::MAX_NAME),
                        "message": format!(
                            "the name is longer than {} characters; an instance's name is also a label value",
                            appbahn_template::names::MAX_NAME
                        ),
                    }],
                    "properties": {
                        "spec": appbahn_template::spec_schema(parameters, spec),
                        "status": generated_status_schema(),
                    },
                }},
            }],
        },
    });
    serde_json::from_value(value).expect("the generated CRD matches the CRD type")
}

/// Whether a live CRD is as `generated`: its spec, and the labels and
/// annotations AppBahn sets.
pub fn as_generated(live: &CustomResourceDefinition, generated: &CustomResourceDefinition) -> bool {
    let kept = |want: &Option<std::collections::BTreeMap<String, String>>,
                have: &Option<std::collections::BTreeMap<String, String>>| {
        want.iter()
            .flatten()
            .all(|(k, v)| have.as_ref().and_then(|h| h.get(k)) == Some(v))
    };
    !drifted(&live.spec, &generated.spec)
        && kept(&generated.metadata.labels, &live.metadata.labels)
        && kept(&generated.metadata.annotations, &live.metadata.annotations)
}

/// Whether a live CRD's spec differs from the generated one, beyond the
/// defaults the API server fills in.
pub fn drifted(
    live: &CustomResourceDefinitionSpec,
    generated: &CustomResourceDefinitionSpec,
) -> bool {
    let normal = |spec: &CustomResourceDefinitionSpec| {
        let mut value = serde_json::to_value(spec).unwrap_or_default();
        if let Some(spec) = value.as_object_mut() {
            if spec.get("conversion") == Some(&json!({"strategy": "None"})) {
                spec.remove("conversion");
            }
            if spec.get("preserveUnknownFields") == Some(&json!(false)) {
                spec.remove("preserveUnknownFields");
            }
        }
        value
    };
    normal(live) != normal(generated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use appbahn_api::{CrdIdentity, TEMPLATE_LABEL};

    fn spec() -> ResourceTemplateSpec {
        ResourceTemplateSpec {
            crd: CrdIdentity {
                group: "templates.appbahn.cloud".into(),
                kind: "Store".into(),
                plural: "stores".into(),
                version: "v1".into(),
            },
            template_version: "1.0.0".into(),
            required_crds: Vec::new(),
            install_hint: None,
            parameters: None,
            manifests: Vec::new(),
            ready_when: None,
            provides: Vec::new(),
            outputs: Default::default(),
            outputs_from: None,
            conditions: Default::default(),
            requires: Default::default(),
            restore_from: Vec::new(),
            observes: Vec::new(),
            deletion_policies: Vec::new(),
            ui: None,
            tenancy: None,
        }
    }

    #[test]
    fn the_crd_is_namespaced_in_the_appbahn_category_with_one_version() {
        let parameters = json!({"type": "object", "properties": {"size": {"type": "string"}}});
        let crd = generated("store", &spec(), &parameters);
        assert_eq!(
            crd.metadata.name.as_deref(),
            Some("stores.templates.appbahn.cloud")
        );
        assert_eq!(crd.spec.scope, "Namespaced");
        assert_eq!(crd.spec.names.categories, Some(vec!["appbahn".to_owned()]));
        assert_eq!(crd.spec.versions.len(), 1);
        let labels = crd.metadata.labels.expect("labels");
        assert_eq!(labels.get(MANAGED_BY).map(String::as_str), Some("appbahn"));
        assert_eq!(
            labels.get(TEMPLATE_LABEL).map(String::as_str),
            Some("store")
        );

        let version = &crd.spec.versions[0];
        let columns: Vec<_> = version
            .additional_printer_columns
            .iter()
            .flatten()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(columns, ["Template", "Version", "Ready", "Age"]);
        let schema = serde_json::to_value(&version.schema).expect("schema");
        let spec_props = &schema["openAPIV3Schema"]["properties"]["spec"]["properties"];
        for field in [
            "size",
            "deletionPolicy",
            "dependencies",
            "adopt",
            "migrateFrom",
        ] {
            assert!(spec_props.get(field).is_some(), "{field}");
        }
        assert_eq!(
            schema["openAPIV3Schema"]["properties"]["status"],
            generated_status_schema()
        );
        assert_eq!(
            schema["openAPIV3Schema"]["x-kubernetes-validations"][0]["rule"],
            "self.metadata.name.size() <= 63"
        );
    }

    #[test]
    fn the_template_s_columns_are_printer_columns_between_ready_and_age() {
        let parameters = json!({"type": "object", "properties": {
            "size": {"type": "string"},
            "replicas": {"type": "integer"},
            "backup": {"type": "object", "properties": {"enabled": {"type": "boolean"}}},
        }});
        let mut template = spec();
        template.ui = Some(
            serde_json::from_value(json!({"columns": [
                {"name": "Size", "value": "${params.size}"},
                {"name": "Replicas", "value": "${params.replicas}"},
                {"name": "Backups", "value": "${params.backup.enabled}"},
            ]}))
            .expect("hints"),
        );
        let crd = serde_json::to_value(generated("store", &template, &parameters)).expect("json");
        let columns = &crd["spec"]["versions"][0]["additionalPrinterColumns"];
        let names: Vec<_> = columns
            .as_array()
            .expect("columns")
            .iter()
            .map(|c| c["name"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(
            names,
            [
                "Template", "Version", "Ready", "Size", "Replicas", "Backups", "Age"
            ]
        );
        assert_eq!(
            columns[3],
            json!({"name": "Size", "type": "string", "jsonPath": ".spec.size"})
        );
        assert_eq!(
            columns[4],
            json!({"name": "Replicas", "type": "integer", "jsonPath": ".spec.replicas"})
        );
        assert_eq!(
            columns[5],
            json!({"name": "Backups", "type": "boolean", "jsonPath": ".spec.backup.enabled"})
        );

        // Changing the columns is drift the controller corrects.
        let before = generated("store", &template, &parameters).spec;
        template.ui = Some(
            serde_json::from_value(json!({"columns": [
                {"name": "Size", "value": "${params.size}"},
            ]}))
            .expect("hints"),
        );
        assert!(drifted(
            &before,
            &generated("store", &template, &parameters).spec
        ));
    }

    #[test]
    fn a_stateful_template_retains_by_default_and_keeps_its_rules() {
        let parameters = json!({"type": "object", "properties": {
            "storage": {
                "type": "string",
                "default": "10Gi",
                "x-kubernetes-validations": [{
                    "rule": "quantity(self).compareTo(quantity(oldSelf)) >= 0",
                    "message": "storage may only grow",
                }],
            },
            "topics": {
                "type": "array",
                "x-kubernetes-list-type": "map",
                "x-kubernetes-list-map-keys": ["name"],
                "items": {
                    "type": "object",
                    "required": ["name"],
                    "properties": {"name": {"type": "string"}, "partitions": {"type": "integer"}},
                    "x-kubernetes-validations": [{
                        "rule": "self.partitions >= oldSelf.partitions",
                        "message": "partitions may only grow",
                    }],
                },
            },
        }});
        let spec_of = |template: &ResourceTemplateSpec| {
            let crd =
                serde_json::to_value(generated("store", template, &parameters)).expect("json");
            crd["spec"]["versions"][0]["schema"]["openAPIV3Schema"]["properties"]["spec"].clone()
        };
        let plain = spec_of(&spec());
        assert_eq!(plain["properties"]["deletionPolicy"]["default"], "Delete");
        for name in ["storage", "topics"] {
            assert_eq!(
                plain["properties"][name], parameters["properties"][name],
                "{name} keeps its rules"
            );
        }

        let mut stateful = spec();
        stateful.manifests = serde_json::from_value(json!([{"id": "data", "template": {
            "apiVersion": "v1", "kind": "PersistentVolumeClaim",
            "metadata": {"name": "${resource.metadata.name}"},
        }}]))
        .expect("a manifest");
        let spec = spec_of(&stateful);
        assert_eq!(spec["properties"]["deletionPolicy"]["default"], "Retain");
    }

    /// Whether a schema has an empty map the API server would drop, such
    /// as `properties: {}`.
    fn empty_map(value: &Value) -> Option<String> {
        match value {
            Value::Object(map) => map.iter().find_map(|(k, v)| match v {
                Value::Object(m) if m.is_empty() => Some(k.clone()),
                v => empty_map(v).map(|p| format!("{k}.{p}")),
            }),
            Value::Array(items) => items.iter().find_map(empty_map),
            _ => None,
        }
    }

    #[test]
    fn the_generated_crd_has_no_empty_map_the_api_server_would_drop() {
        for parameters in [
            json!({"type": "object"}),
            json!({"type": "object", "properties": {"size": {"type": "string"}}}),
        ] {
            let crd = serde_json::to_value(generated("store", &spec(), &parameters)).expect("json");
            let schema = &crd["spec"]["versions"][0]["schema"];
            assert_eq!(empty_map(schema), None, "{schema}");
        }
    }

    #[test]
    fn server_defaults_are_no_drift_but_an_added_field_is() {
        let parameters = json!({"type": "object", "properties": {"size": {"type": "string"}}});
        let generated = generated("store", &spec(), &parameters).spec;
        let mut live = serde_json::to_value(&generated).expect("spec");
        live["conversion"] = json!({"strategy": "None"});
        let defaulted: CustomResourceDefinitionSpec =
            serde_json::from_value(live.clone()).expect("spec");
        assert!(!drifted(&defaulted, &generated));

        live["versions"][0]["schema"]["openAPIV3Schema"]["properties"]["spec"]["properties"]["extra"] =
            json!({"type": "string"});
        let edited: CustomResourceDefinitionSpec = serde_json::from_value(live).expect("spec");
        assert!(drifted(&edited, &generated));
    }
    #[test]
    fn a_live_crd_is_as_generated_with_others_labels_but_not_without_its_own() {
        let parameters = json!({"type": "object"});
        let generated = generated("store", &spec(), &parameters);
        let mut live = generated.clone();
        live.metadata
            .labels
            .get_or_insert_default()
            .insert("someone.example.com/else".into(), "yes".into());
        live.metadata.resource_version = Some("7".into());
        assert!(as_generated(&live, &generated));
        live.metadata
            .labels
            .get_or_insert_default()
            .remove(TEMPLATE_LABEL);
        assert!(!as_generated(&live, &generated));
        let mut annotated = generated.clone();
        annotated.metadata.annotations = None;
        assert!(!as_generated(&annotated, &generated));
        let mut edited = generated.clone();
        edited.spec.names.short_names = Some(vec!["st".into()]);
        assert!(!as_generated(&edited, &generated));
    }
}
