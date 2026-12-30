//! UI hints: how the UI's form shows a template's parameters, in the
//! template's `ui`. The parameter schema alone validates; the hints only
//! arrange it, and say how the instance's view shows its outputs and which
//! columns its list and `kubectl get` show. They are checked with the rest
//! of the template: a group, widget, output hint or column that names
//! nothing the template has, or a widget that does not fit its parameter's
//! type, is refused. The kind's schema lists the widgets and the layouts,
//! so the API server refuses one that does not exist.

use std::collections::BTreeSet;

use appbahn_api::{BUILT_IN_COLUMNS, Layout, ResourceTemplateSpec, UiColumn, Widget, WidgetType};
use appbahn_cel::{Env, Type};
use serde_json::Value;

use crate::expr::{one_expression, program};
use crate::parameters::SECRET_KEYWORD;
use crate::path::{Step, at};
use crate::rejection::{Rejection, reason};

/// Checks `ui`: a wizard has groups; each group has a title and shows
/// top-level parameters, each in one group at most; each widget is for a
/// top-level parameter whose schema it fits; each `visibleWhen` and
/// `enabledWhen` is one expression of type bool over `params`; each output
/// hint is for an output the template has; each column has a name of its
/// own and shows one plain parameter.
pub(crate) fn check(template: &ResourceTemplateSpec, parameters: &Value) -> Result<(), Rejection> {
    let Some(ui) = &template.ui else {
        return Ok(());
    };
    if ui.layout == Some(Layout::Wizard) && ui.groups.is_empty() {
        return Err(Rejection::new(
            reason::INVALID_HINTS,
            "ui.layout wizard shows the groups as steps, and ui has no groups".to_owned(),
        )
        .at(at!["ui", "layout"]));
    }
    let env = Env::new([("params", Type::from_schema("params", parameters))])
        .map_err(|e| Rejection::new(reason::INVALID_HINTS, e.to_string()).at(at!["ui"]))?;
    let schema = |name: &str| parameters["properties"].get(name);
    let mut grouped = BTreeSet::new();
    for (i, group) in ui.groups.iter().enumerate() {
        conditions(
            &env,
            &format!("ui.groups[{i}]"),
            &group.visible_when,
            &group.enabled_when,
            at!["ui", "groups", i],
        )?;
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
        conditions(
            &env,
            &format!("ui.widgets.{name}"),
            &widget.visible_when,
            &widget.enabled_when,
            at!["ui", "widgets", name],
        )?;
    }
    for (key, hint) in &ui.outputs {
        let invalid =
            |m: String| Err(Rejection::new(reason::INVALID_HINTS, m).at(at!["ui", "outputs", key]));
        if !template.outputs.contains_key(key) {
            return invalid(format!(
                "ui.outputs has a hint for {key:?}, which is not an output"
            ));
        }
        if hint.label.as_ref().is_some_and(|l| l.trim().is_empty()) {
            return invalid(format!("the hint of the output {key:?} has an empty label"));
        }
    }
    let mut names = BTreeSet::new();
    for (i, column) in ui.columns.iter().enumerate() {
        let name = column.name.trim();
        let invalid = |m: String, field: &str| {
            Err(Rejection::new(reason::INVALID_HINTS, m).at(at!["ui", "columns", i, field]))
        };
        if name.is_empty() {
            return invalid(format!("ui.columns[{i}] has no name"), "name");
        }
        if let Some(own) = BUILT_IN_COLUMNS
            .iter()
            .find(|c| c.eq_ignore_ascii_case(name))
        {
            return invalid(
                format!("the column {name:?} is named as the column {own} every kind has"),
                "name",
            );
        }
        if !names.insert(name.to_ascii_lowercase()) {
            return invalid(format!("ui.columns has the column {name:?} twice"), "name");
        }
        if let Err(m) = column_type(column, parameters) {
            return invalid(m, "value");
        }
    }
    Ok(())
}

/// Checks a group's or a widget's `visibleWhen` and `enabledWhen`, at
/// `place`: each, when set, one expression of type bool over `params`.
fn conditions(
    env: &Env,
    place: &str,
    visible: &Option<String>,
    enabled: &Option<String>,
    at: Vec<Step>,
) -> Result<(), Rejection> {
    for (field, text) in [("visibleWhen", visible), ("enabledWhen", enabled)] {
        let Some(text) = text else { continue };
        let mut at = at.clone();
        at.push(Step::from(field));
        let invalid = |m: String| Rejection::new(reason::INVALID_HINTS, m).at(at.clone());
        let expr = one_expression(text, &format!("{place}.{field}")).map_err(invalid)?;
        let compiled =
            program(env, &format!("{place}.{field}"), expr).map_err(|r| invalid(r.message))?;
        if !matches!(compiled.result_type(), Type::Bool | Type::Dyn) {
            return Err(invalid(format!(
                "{place}.{field} is of type {}, not bool",
                compiled.result_type()
            )));
        }
    }
    Ok(())
}

/// The printer column type of the parameter a column shows, or why it
/// cannot show it: its value is no plain parameter, names none, or names
/// one that is secret or not a string, integer, number or boolean.
pub fn column_type(column: &UiColumn, parameters: &Value) -> Result<&'static str, String> {
    let name = column.name.trim();
    let Some(path) = column.parameter() else {
        return Err(format!(
            "the column {name:?} shows {:?}; a column shows one parameter, as ${{params.<name>}}, which kubectl reads as a JSONPath",
            column.value
        ));
    };
    let mut node = parameters;
    for part in &path {
        if node.get(SECRET_KEYWORD) == Some(&Value::Bool(true)) {
            break;
        }
        node = match node["properties"].get(*part) {
            Some(n) => n,
            None => {
                return Err(format!(
                    "the column {name:?} shows params.{}, which is not a parameter",
                    path.join(".")
                ));
            }
        };
    }
    if node.get(SECRET_KEYWORD) == Some(&Value::Bool(true)) {
        return Err(format!(
            "the column {name:?} shows params.{}, a secret parameter, which is not in the spec",
            path.join(".")
        ));
    }
    match node["type"].as_str() {
        Some("string") => Ok("string"),
        Some("integer") => Ok("integer"),
        Some("number") => Ok("number"),
        Some("boolean") => Ok("boolean"),
        _ => Err(format!(
            "the column {name:?} shows params.{}, which is not a string, integer, number or boolean",
            path.join(".")
        )),
    }
}

/// Whether `widget` fits the parameter `name` with the schema `param`, or
/// why not.
fn fits(name: &str, widget: &Widget, param: &Value) -> Result<(), String> {
    let kind = widget.type_;
    let ty = param["type"].as_str().unwrap_or_default();
    let values: Option<Vec<String>> = param["enum"].as_array().map(|values| {
        values
            .iter()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
            .collect()
    });
    let numeric = matches!(ty, "integer" | "number");
    let (fit, needs) = match kind {
        WidgetType::Text | WidgetType::Textarea | WidgetType::ClusterPicker => {
            (ty == "string", "a string")
        }
        WidgetType::Number => (numeric, "an integer or a number"),
        WidgetType::Slider => (
            numeric && param.get("minimum").is_some() && param.get("maximum").is_some(),
            "an integer or a number with a minimum and a maximum",
        ),
        WidgetType::Toggle => (ty == "boolean", "a boolean"),
        WidgetType::Radio | WidgetType::Select => (values.is_some(), "a parameter with an enum"),
    };
    let picker = kind == WidgetType::ClusterPicker;
    let kind = kind.as_str();
    if !fit {
        return Err(format!(
            "the widget {kind} of {name:?} needs {needs}, and {name:?} is not"
        ));
    }
    if !widget.labels.is_empty() {
        let Some(values) =
            values.filter(|_| matches!(widget.type_, WidgetType::Radio | WidgetType::Select))
        else {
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
    match (picker, &widget.kind) {
        (true, None) => Err(format!(
            "the clusterPicker of {name:?} needs the kind it picks from, such as StorageClass"
        )),
        (true, Some(_)) | (false, None) => Ok(()),
        (false, Some(_)) => Err(format!(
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
            "outputs": {"uri": "postgresql://db", "host": "db"},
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
            "backup": {"type": "object", "properties": {
                "schedule": {"type": "string"},
                "tags": {"type": "array", "items": {"type": "string"}},
            }},
            "token": {"type": "string", "x-appbahn-secret": true},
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
        let unknown_widget = serde_json::from_value::<ResourceTemplateSpec>(json!({
            "crd": {"group": "templates.example.com", "kind": "Db", "plural": "dbs", "version": "v1"},
            "templateVersion": "1.0.0",
            "ui": {"widgets": {"size": {"type": "dial"}}},
        }))
        .expect_err("refused")
        .to_string();
        assert!(
            unknown_widget.contains("unknown variant `dial`"),
            "{unknown_widget}"
        );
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

    #[test]
    fn a_wizard_has_groups_and_conditions_are_bool_expressions_over_params() {
        check(
            &template(json!({
                "layout": "wizard",
                "groups": [
                    {"title": "Basics", "fields": ["size"]},
                    {"title": "Scale", "fields": ["instances", "replicas"],
                     "visibleWhen": "${params.size != 'small'}",
                     "enabledWhen": "${!params.tls}"},
                ],
                "widgets": {
                    "replicas": {"type": "number", "visibleWhen": "${params.instances > 1}"},
                    "instances": {"type": "slider", "step": 2},
                    "schedule": {"type": "text", "enabledWhen": "${has(params.tls) && params.tls}"},
                },
            })),
            &parameters(),
        )
        .expect("accepted");

        let layout = serde_json::from_value::<ResourceTemplateSpec>(json!({
            "crd": {"group": "templates.example.com", "kind": "Db", "plural": "dbs", "version": "v1"},
            "templateVersion": "1.0.0",
            "ui": {"layout": "tabs"},
        }))
        .expect_err("refused")
        .to_string();
        assert!(layout.contains("unknown variant `tabs`"), "{layout}");
        let empty = message(json!({"layout": "wizard"}));
        assert!(empty.contains("no groups"), "{empty}");
        for (condition, says) in [
            ("params.size == 'small'", "one expression"),
            ("${params.size} and ${params.tls}", "one expression"),
            ("${params.sise == 'small'}", "sise"),
            ("${params.size}", "not bool"),
            ("${params.instances +}", "params.instances"),
        ] {
            let group = message(json!({"groups": [
                {"title": "A", "fields": ["size"], "visibleWhen": condition},
            ]}));
            assert!(group.contains(says), "{condition}: {group}");
            let widget =
                message(json!({"widgets": {"size": {"type": "select", "enabledWhen": condition}}}));
            assert!(widget.contains(says), "{condition}: {widget}");
        }
    }

    #[test]
    fn output_hints_name_outputs_and_columns_show_one_plain_parameter_each() {
        check(
            &template(json!({
                "outputs": {
                    "uri": {"label": "Connection string", "order": 1, "masked": true, "copy": true},
                    "host": {"label": "Host", "link": true},
                },
                "columns": [
                    {"name": "Size", "value": "${params.size}"},
                    {"name": "Servers", "value": "${ params.instances }"},
                    {"name": "TLS", "value": "${params.tls}"},
                    {"name": "Schedule", "value": "${params.backup.schedule}"},
                ],
            })),
            &parameters(),
        )
        .expect("accepted");

        let unknown = message(json!({"outputs": {"url": {"label": "URL"}}}));
        assert!(
            unknown.contains("\"url\", which is not an output"),
            "{unknown}"
        );
        let label = message(json!({"outputs": {"uri": {"label": " "}}}));
        assert!(label.contains("empty label"), "{label}");

        let column =
            |name: &str, value: &str| message(json!({"columns": [{"name": name, "value": value}]}));
        assert!(column("", "${params.size}").contains("has no name"));
        for own in ["Name", "ready", "AGE", "Template", "version"] {
            let m = column(own, "${params.size}");
            assert!(m.contains("every kind has"), "{m}");
        }
        let twice = message(json!({"columns": [
            {"name": "Size", "value": "${params.size}"},
            {"name": "size", "value": "${params.instances}"},
        ]}));
        assert!(twice.contains("twice"), "{twice}");
        for value in [
            "${params.size == 'large' ? 'Prod' : 'Dev'}",
            "${string(params.instances)}",
            "${outputs.host}",
            "size: ${params.size}",
            "params.size",
        ] {
            let m = column("Size", value);
            assert!(m.contains("a column shows one parameter"), "{value}: {m}");
        }
        let missing = column("Color", "${params.color}");
        assert!(
            missing.contains("params.color, which is not a parameter"),
            "{missing}"
        );
        for (value, path) in [
            ("${params.backup}", "backup"),
            ("${params.backup.tags}", "backup.tags"),
        ] {
            let m = column("Backup", value);
            assert!(
                m.contains(&format!(
                    "params.{path}, which is not a string, integer, number or boolean"
                )),
                "{m}"
            );
        }
        let secret = column("Token", "${params.token}");
        assert!(secret.contains("a secret parameter"), "{secret}");
    }

    #[test]
    fn a_column_s_parameter_is_its_path_and_its_json_path_reads_the_spec() {
        let column = |value: &str| UiColumn {
            name: "C".into(),
            value: value.into(),
        };
        assert_eq!(column("${params.a.b}").parameter(), Some(vec!["a", "b"]));
        assert_eq!(
            column("${params.size}").json_path().as_deref(),
            Some(".spec.size")
        );
        for value in [
            "${params}",
            "${params.}",
            "${params.a-b}",
            "${params.a[0]}",
            "${resource.spec.a}",
        ] {
            assert_eq!(column(value).parameter(), None, "{value}");
        }
    }
}
