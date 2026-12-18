//! UI hints: how the UI's form shows a template's parameters, in the
//! template's `ui`. The parameter schema alone validates; the hints only
//! arrange it. They are checked with the rest of the template: a group or
//! widget that names no parameter, a widget that does not exist, or one
//! that does not fit its parameter's type is refused.

use std::collections::BTreeSet;

use appbahn_api::{ResourceTemplateSpec, Widget};
use serde_json::Value;

use crate::check::{Rejection, reason};
use crate::path::at;

/// The widgets the UI has.
pub const WIDGETS: [&str; 8] = [
    "text",
    "textarea",
    "number",
    "slider",
    "toggle",
    "radio",
    "select",
    "clusterPicker",
];

/// Checks `ui`: each group has a title and shows top-level parameters, each
/// in one group at most; each widget is one the UI has, for a top-level
/// parameter whose schema it fits.
pub(crate) fn check(template: &ResourceTemplateSpec, parameters: &Value) -> Result<(), Rejection> {
    let Some(ui) = &template.ui else {
        return Ok(());
    };
    let schema = |name: &str| parameters["properties"].get(name);
    let mut grouped = BTreeSet::new();
    for (i, group) in ui.groups.iter().enumerate() {
        if group.title.trim().is_empty() {
            return Err(Rejection::new(
                reason::INVALID_HINTS,
                format!("ui.groups[{i}] has no title"),
            )
            .at(at!["ui", "groups", i, "title"]));
        }
        for (j, field) in group.fields.iter().enumerate() {
            let invalid = |m: String| {
                Err(Rejection::new(reason::INVALID_HINTS, m)
                    .at(at!["ui", "groups", i, "fields", j]))
            };
            if schema(field).is_none() {
                return invalid(format!(
                    "ui.groups[{i}] shows {field:?}, which is not a parameter"
                ));
            }
            if !grouped.insert(field.as_str()) {
                return invalid(format!("ui.groups shows {field:?} twice"));
            }
        }
    }
    for (name, widget) in &ui.widgets {
        let Some(param) = schema(name) else {
            return Err(Rejection::new(
                reason::INVALID_HINTS,
                format!("ui.widgets has a widget for {name:?}, which is not a parameter"),
            )
            .at(at!["ui", "widgets", name]));
        };
        fits(name, widget, param)
            .map_err(|m| Rejection::new(reason::INVALID_HINTS, m).at(at!["ui", "widgets", name]))?;
    }
    Ok(())
}

/// Whether `widget` fits the parameter `name` with the schema `param`, or
/// why not.
fn fits(name: &str, widget: &Widget, param: &Value) -> Result<(), String> {
    let kind = widget.type_.as_str();
    if !WIDGETS.contains(&kind) {
        return Err(format!(
            "the widget of {name:?} is {kind:?}, not one of {}",
            WIDGETS.join(", ")
        ));
    }
    let ty = param["type"].as_str().unwrap_or_default();
    let values: Option<Vec<String>> = param["enum"].as_array().map(|values| {
        values
            .iter()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
            .collect()
    });
    let numeric = matches!(ty, "integer" | "number");
    let (fit, needs) = match kind {
        "text" | "textarea" | "clusterPicker" => (ty == "string", "a string"),
        "number" => (numeric, "an integer or a number"),
        "slider" => (
            numeric && param.get("minimum").is_some() && param.get("maximum").is_some(),
            "an integer or a number with a minimum and a maximum",
        ),
        "toggle" => (ty == "boolean", "a boolean"),
        _ => (values.is_some(), "a parameter with an enum"),
    };
    if !fit {
        return Err(format!(
            "the widget {kind} of {name:?} needs {needs}, and {name:?} is not"
        ));
    }
    if !widget.labels.is_empty() {
        let Some(values) = values.filter(|_| matches!(kind, "radio" | "select")) else {
            return Err(format!(
                "the widget {kind} of {name:?} has labels; only radio and select label their values"
            ));
        };
        if let Some(value) = widget.labels.keys().find(|v| !values.contains(v)) {
            return Err(format!(
                "the widget of {name:?} labels {value:?}, which is not a value of its enum"
            ));
        }
    }
    match (kind, &widget.kind) {
        ("clusterPicker", None) => Err(format!(
            "the clusterPicker of {name:?} needs the kind it picks from, such as StorageClass"
        )),
        ("clusterPicker", Some(_)) | (_, None) => Ok(()),
        (_, Some(_)) => Err(format!(
            "the widget {kind} of {name:?} has a kind; only a clusterPicker picks objects of a kind"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn template(ui: Value) -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Db", "plural": "dbs", "version": "v1"},
            "templateVersion": "1.0.0",
            "ui": ui,
        }))
        .expect("a template")
    }

    fn parameters() -> Value {
        json!({"type": "object", "properties": {
            "size": {"type": "string", "enum": ["small", "large"]},
            "instances": {"type": "integer", "minimum": 0, "maximum": 9},
            "replicas": {"type": "integer"},
            "schedule": {"type": "string"},
            "storageClass": {"type": "string"},
            "tls": {"type": "boolean"},
        }})
    }

    fn message(ui: Value) -> String {
        let r = check(&template(ui), &parameters()).expect_err("refused");
        assert_eq!(r.reason, reason::INVALID_HINTS);
        r.message
    }

    #[test]
    fn hints_name_parameters_and_widgets_that_fit_their_type() {
        check(
            &template(json!({
                "groups": [{"title": "Basics", "fields": ["size", "instances"]},
                           {"title": "Backups", "fields": ["schedule"]}],
                "widgets": {
                    "size": {"type": "radio", "labels": {"small": "Dev", "large": "Prod"}},
                    "instances": {"type": "slider"},
                    "replicas": {"type": "number"},
                    "schedule": {"type": "text"},
                    "storageClass": {"type": "clusterPicker", "kind": "StorageClass"},
                    "tls": {"type": "toggle"},
                },
            })),
            &parameters(),
        )
        .expect("accepted");

        let unknown_field = message(json!({"widgets": {"sise": {"type": "radio"}}}));
        assert!(
            unknown_field.contains("\"sise\", which is not a parameter"),
            "{unknown_field}"
        );
        let unknown_widget = message(json!({"widgets": {"size": {"type": "dial"}}}));
        assert!(unknown_widget.contains("\"dial\""), "{unknown_widget}");
        for (widget, param) in [
            ("toggle", "size"),
            ("number", "schedule"),
            ("slider", "replicas"),
            ("radio", "schedule"),
            ("text", "instances"),
        ] {
            let misfit = message(json!({"widgets": {param: {"type": widget}}}));
            assert!(
                misfit.contains(&format!("the widget {widget} of {param:?} needs")),
                "{misfit}"
            );
        }
        let grouped = message(json!({"groups": [{"title": "Basics", "fields": ["color"]}]}));
        assert!(
            grouped.contains("\"color\", which is not a parameter"),
            "{grouped}"
        );
        let twice = message(json!({"groups": [
            {"title": "A", "fields": ["size"]}, {"title": "B", "fields": ["size"]},
        ]}));
        assert!(twice.contains("twice"), "{twice}");
        let label =
            message(json!({"widgets": {"size": {"type": "select", "labels": {"huge": "Huge"}}}}));
        assert!(label.contains("\"huge\""), "{label}");
        let picker = message(json!({"widgets": {"storageClass": {"type": "clusterPicker"}}}));
        assert!(picker.contains("needs the kind"), "{picker}");
    }
}
