//! The changes a person makes from the UI: each one request to the API
//! server, made as the person, of an object anyone could send with
//! `kubectl`. Creating an instance starts at its template's form: the
//! parameter schema and UI hints the web app builds the form from, and
//! whether the person may create the kind in the namespace, and what its
//! pickers of other resources offer.

use std::collections::{BTreeMap, BTreeSet};

use appbahn_api::{CrdIdentity, ResourceTemplate, Ui};
use kube::ResourceExt;
use kube::core::response::Status;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use crate::access::{Action, Question};

/// The field manager of the UI's writes, as `kubectl` names its own.
pub const FIELD_MANAGER: &str = "appbahn-ui";

/// What the web app builds a template's form from.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    /// The template's name.
    pub template: String,
    pub template_version: String,
    /// The `apiVersion` of the kind it generates, `<group>/<version>`.
    pub api_version: String,
    pub kind: String,
    /// The kind's CRD name, `<plural>.<group>`.
    pub crd: String,
    /// The namespace the instance would be created in.
    pub namespace: String,
    /// The parameters' OpenAPI v3 schema, as the template has it: an
    /// object whose properties are the instance's `spec`.
    #[schema(value_type = Object)]
    pub parameters: Value,
    /// The template's UI hints.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui: Option<Ui>,
    /// Whether the person may create the instance.
    pub create: Action,
    /// What each `clusterPicker` offers in the namespace, by parameter.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub choices: BTreeMap<String, Choices>,
    /// The template's slots, by name, which `spec.dependencies` fills; `*`
    /// takes resources of any name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub slots: BTreeMap<String, FormSlot>,
    /// What a picker of resources offers in the namespace, by the contract
    /// they provide: one per slot's contract and per contract a parameter
    /// with `x-appbahn-ref` names, and `*` for a slot of any.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub offers: BTreeMap<String, Offer>,
    /// The parameters whose text may hold `${{ }}` expressions over the
    /// outputs of what the instance uses, by their path, such as `env`:
    /// each a map of texts the template passes to `expand()`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub expressions: Vec<String>,
    /// The instance the form edits, when it edits one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<Editing>,
}

/// An instance as the edit form starts from it.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Editing {
    pub name: String,
    /// Its `resourceVersion`, which the `kubectl patch` command the form
    /// shows names.
    pub resource_version: String,
    /// Its `metadata.generation`, which only a change to its spec moves: the
    /// change names it, so a change made meanwhile by someone else is
    /// refused rather than overwritten.
    pub generation: i64,
    /// Its spec, as the API server keeps it, defaults filled in.
    #[schema(value_type = std::collections::BTreeMap<String, Value>)]
    pub spec: Value,
    /// Whether the person may change it.
    pub update: Action,
}

/// A change to an instance's parameters, as `kubectl patch --type merge`
/// sends it: `spec` holds the parameters that change, `null` for one that
/// goes back to its default.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstanceChange {
    /// `<group>/<version>` of a kind a template generates.
    pub api_version: String,
    pub kind: String,
    pub metadata: ChangedMetadata,
    /// The JSON merge patch of the parameters.
    #[schema(value_type = std::collections::BTreeMap<String, Value>)]
    pub spec: Value,
}

/// The instance a change is to, and the generation of its spec it was
/// made against.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangedMetadata {
    pub name: String,
    pub namespace: String,
    pub generation: i64,
}

/// The question that decides whether the person may `verb` (`patch` or
/// `delete`) instances of `crd`, `<plural>.<group>`, in `namespace`.
pub fn question(verb: &str, crd: &str, namespace: &str) -> Question {
    let (plural, group) = crd.split_once('.').unwrap_or((crd, ""));
    Question::object(verb, group, plural, namespace, "")
}

/// The merge patch a change sends: the parameters, and `version`, the
/// `resourceVersion` of the instance as read just before, so nothing
/// written since is overwritten.
pub fn patch(change: &InstanceChange, version: &str) -> Value {
    serde_json::json!({
        "metadata": {"resourceVersion": version},
        "spec": change.spec,
    })
}

/// What a change made since the form opened says.
const CHANGED: &str = "It changed since you opened it: open it again to see the change.";

/// The names a `clusterPicker` offers: the objects of its kind in the
/// namespace, or every StorageClass, as far as the person may list them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct Choices {
    /// Sorted.
    pub names: Vec<String>,
    /// The permission the person lacks to list them, such as
    /// `list secrets in shop`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denied: Option<String>,
}

/// A slot of a template, as its form shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FormSlot {
    /// The contract a resource that fills it provides; none for `*`,
    /// whose resources may provide any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<String>,
    /// Whether an instance may leave it empty.
    pub optional: bool,
    /// Whether it takes several resources, each under a name of its own.
    pub multiple: bool,
}

/// The key of `offers` for a slot that takes resources of any contract.
pub const ANY: &str = "*";

/// The resources a picker offers: the instances of the namespace whose
/// template provides the contract, as far as the person may read them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct Offer {
    /// The kinds whose instances it offers, sorted: a name typed in that
    /// none of the instances has is of one of them.
    pub kinds: Vec<String>,
    /// Sorted by name, then kind.
    pub instances: Vec<Offered>,
    /// The permissions the person lacks to list the instances of some of
    /// the kinds, such as `list postgres.templates.appbahn.cloud in shop`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
}

/// An instance a picker offers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
pub struct Offered {
    pub name: String,
    pub kind: String,
}

/// The function a template expands texts with, and what it calls it with
/// here: a parameter, and nothing else.
const EXPAND: &str = "expand(";
const PARAMS: &str = "params.";

/// The parameters `template` passes to `expand()`, by their path.
fn expanded(template: &ResourceTemplate) -> BTreeSet<String> {
    fn within(value: &Value, out: &mut BTreeSet<String>) {
        match value {
            Value::String(text) => {
                for call in text.split(EXPAND).skip(1) {
                    let path = call
                        .split_once(')')
                        .and_then(|(argument, _)| argument.trim().strip_prefix(PARAMS));
                    out.extend(
                        path.filter(|p| {
                            p.chars()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
                        })
                        .map(str::to_owned),
                    );
                }
            }
            Value::Object(map) => map.values().for_each(|v| within(v, out)),
            Value::Array(list) => list.iter().for_each(|v| within(v, out)),
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    for manifest in &template.spec.manifests {
        within(&manifest.template, &mut out);
    }
    out
}

/// The contracts the pickers of `template`'s form offer resources of: each
/// slot's, `*` for the slot `*`, and each one a parameter names with
/// `x-appbahn-ref`.
pub fn contracts(template: &ResourceTemplate) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = template
        .spec
        .requires
        .values()
        .map(|s| s.contract.clone().unwrap_or_else(|| ANY.to_owned()))
        .collect();
    if let Some(parameters) = &template.spec.parameters {
        references(parameters, &mut out);
    }
    out
}

/// Adds the contract of every `x-appbahn-ref` in `schema` to `out`.
fn references(schema: &Value, out: &mut BTreeSet<String>) {
    match schema {
        Value::Object(map) => {
            if let Some(Value::String(contract)) = map.get("x-appbahn-ref") {
                out.insert(contract.clone());
            }
            map.values().for_each(|v| references(v, out));
        }
        Value::Array(list) => list.iter().for_each(|v| references(v, out)),
        _ => {}
    }
}

/// The templates among `templates` whose instances a picker of `contract`
/// offers: those that provide it, or for `*` every one that provides a
/// contract.
pub fn providers<'a>(
    templates: impl IntoIterator<Item = &'a ResourceTemplate>,
    contract: &str,
) -> Vec<&'a ResourceTemplate> {
    templates
        .into_iter()
        .filter(|t| {
            if contract == ANY {
                !t.spec.provides.is_empty()
            } else {
                t.spec.provides.iter().any(|p| p == contract)
            }
        })
        .collect()
}

/// What a `clusterPicker` picks from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The cluster's StorageClasses.
    StorageClass,
    /// Secrets in the namespace, by name only.
    Secret,
    /// ConfigMaps in the namespace, by name only.
    ConfigMap,
    /// Instances in the namespace of the kind a template generates as this
    /// CRD, `<plural>.<group>`.
    Instances(String),
}

impl Pick {
    /// What a picker of `kind` picks from: one of the cluster's kinds it
    /// names, or the instances of a generated kind of that name, the first
    /// of `crds`, the CRDs of the generated kinds so named.
    pub fn of(kind: &str, crds: &[String]) -> Option<Pick> {
        match kind {
            "StorageClass" => Some(Pick::StorageClass),
            "Secret" => Some(Pick::Secret),
            "ConfigMap" => Some(Pick::ConfigMap),
            _ => crds.first().map(|c| Pick::Instances(c.clone())),
        }
    }

    /// The question that decides whether the person sees the names.
    pub fn question(&self, namespace: &str) -> Question {
        match self {
            Pick::StorageClass => Question::cluster("list", "storage.k8s.io", "storageclasses"),
            Pick::Secret => Question::object("list", "", "secrets", namespace, ""),
            Pick::ConfigMap => Question::object("list", "", "configmaps", namespace, ""),
            Pick::Instances(crd) => crate::instances::question(crd, namespace),
        }
    }
}

/// The question that decides whether the person may create instances of
/// `crd` in `namespace`.
pub fn create_question(crd: &CrdIdentity, namespace: &str) -> Question {
    Question::object("create", &crd.group, &crd.plural, namespace, "")
}

/// The slots of `template`, by name, as its form and the canvas show them.
pub fn slots(template: &ResourceTemplate) -> BTreeMap<String, FormSlot> {
    template
        .spec
        .requires
        .iter()
        .map(|(name, slot)| {
            (
                name.clone(),
                FormSlot {
                    contract: slot.contract.clone(),
                    optional: slot.optional,
                    multiple: slot.multiple,
                },
            )
        })
        .collect()
}

/// The form of `template` for an instance in `namespace`.
pub fn form(template: &ResourceTemplate, namespace: &str, create: Action) -> Form {
    let choices = BTreeMap::new();
    let crd = &template.spec.crd;
    Form {
        template: template.name_any(),
        template_version: template.spec.template_version.clone(),
        api_version: format!("{}/{}", crd.group, crd.version),
        kind: crd.kind.clone(),
        crd: crd.crd_name(),
        namespace: namespace.to_owned(),
        parameters: template
            .spec
            .parameters
            .clone()
            .unwrap_or_else(|| serde_json::json!({"type": "object"})),
        ui: template.spec.ui.clone(),
        create,
        choices,
        slots: slots(template),
        offers: BTreeMap::new(),
        expressions: expanded(template).into_iter().collect(),
        instance: None,
    }
}

/// The generated kind an instance is of, by its `apiVersion` and `kind`,
/// among the kinds of `templates`.
pub fn kind_of<'a>(
    api_version: &str,
    kind: &str,
    templates: impl IntoIterator<Item = &'a ResourceTemplate>,
) -> Option<&'a CrdIdentity> {
    templates
        .into_iter()
        .map(|t| &t.spec.crd)
        .find(|c| format!("{}/{}", c.group, c.version) == api_version && c.kind == kind)
}

/// A new instance, as `kubectl create -f` sends it.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewInstance {
    /// `<group>/<version>` of a kind a template generates.
    pub api_version: String,
    pub kind: String,
    pub metadata: NewMetadata,
    /// The parameters.
    #[schema(value_type = std::collections::BTreeMap<String, Value>)]
    #[serde(default)]
    pub spec: Value,
}

/// A new instance's name and namespace.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct NewMetadata {
    pub name: String,
    pub namespace: String,
}

/// An instance the person created, changed or deleted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Changed {
    pub namespace: String,
    /// Its kind's CRD name, `<plural>.<group>`.
    pub crd: String,
    pub name: String,
    /// Its `metadata.generation` after the write, when it still exists: a
    /// change made against the generation before this write is made
    /// against this one now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generation: Option<i64>,
}

/// Why a change was refused: the API server's message, and each field it
/// names, so the form shows each message next to its field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Refusal {
    /// The API server's message, or why the request did not reach it.
    pub message: String,
    /// The API server's reason, such as `Invalid` or `AlreadyExists`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// The fields it names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<Cause>,
}

/// One field the API server refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Cause {
    /// The field as the API server names it, such as `spec.storage` or
    /// `spec.mounts[0].path`; empty when it names none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub field: String,
    pub message: String,
}

impl Refusal {
    /// A refusal of the UI itself, before the API server.
    pub fn plain(message: impl Into<String>) -> Refusal {
        Refusal {
            message: message.into(),
            reason: String::new(),
            causes: Vec::new(),
        }
    }

    /// A change refused because the instance `name` changed since the form
    /// opened.
    pub fn changed(name: &str) -> Refusal {
        Refusal {
            message: format!("{name} was changed by someone else. {CHANGED}"),
            reason: "Conflict".into(),
            causes: Vec::new(),
        }
    }

    /// The API server's refusal. An object that already exists names its
    /// name as the field, which the API server leaves out.
    pub fn of(status: &Status) -> Refusal {
        let mut causes: Vec<Cause> = status
            .details
            .iter()
            .flat_map(|d| &d.causes)
            .map(|c| Cause {
                field: c.field.clone(),
                message: c.message.clone(),
            })
            .collect();
        if causes.is_empty() && status.reason == "Conflict" && status.code == 409 {
            return Refusal {
                message: format!("{} {CHANGED}", status.message),
                reason: status.reason.clone(),
                causes,
            };
        }
        if causes.is_empty() && status.reason == "AlreadyExists" {
            causes.push(Cause {
                field: "metadata.name".into(),
                message: status.message.clone(),
            });
        }
        Refusal {
            message: status.message.clone(),
            reason: status.reason.clone(),
            causes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn template() -> ResourceTemplate {
        serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1",
            "kind": "ResourceTemplate",
            "metadata": {"name": "postgres"},
            "spec": {
                "crd": {"group": "templates.appbahn.cloud", "kind": "Postgres", "plural": "postgres", "version": "v1"},
                "templateVersion": "1.2.0",
                "parameters": {"type": "object", "properties": {"size": {"type": "string"}}},
                "ui": {"widgets": {"size": {"type": "text"}}},
            },
        }))
        .expect("a template")
    }

    #[test]
    fn a_form_holds_the_schema_the_hints_and_the_create_permission() {
        let t = template();
        let question = create_question(&t.spec.crd, "shop");
        assert_eq!(
            question.permission(),
            "create postgres.templates.appbahn.cloud in shop"
        );
        let action = Action {
            allowed: false,
            permission: question.permission(),
        };
        let json = serde_json::to_value(form(&t, "shop", action)).expect("json");
        assert_eq!(json["apiVersion"], "templates.appbahn.cloud/v1");
        assert_eq!(json["crd"], "postgres.templates.appbahn.cloud");
        assert_eq!(json["parameters"]["properties"]["size"]["type"], "string");
        assert_eq!(json["ui"]["widgets"]["size"]["type"], "text");
        assert_eq!(json["create"]["allowed"], false);
    }

    fn webapp() -> ResourceTemplate {
        serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1",
            "kind": "ResourceTemplate",
            "metadata": {"name": "webapp"},
            "spec": {
                "crd": {"group": "templates.appbahn.cloud", "kind": "WebApp", "plural": "webapps", "version": "v1"},
                "templateVersion": "1.0.0",
                "parameters": {"type": "object", "properties": {"mounts": {
                    "type": "array",
                    "items": {"type": "object", "properties": {
                        "volume": {"type": "string", "x-appbahn-ref": "volume/v1"},
                    }},
                }}},
                "requires": {"*": {}, "cache": {"contract": "redis/v1", "optional": true}},
            },
        }))
        .expect("a template")
    }

    #[test]
    fn a_form_says_which_parameters_hold_expressions() {
        let mut t = webapp();
        t.spec.manifests = serde_json::from_value(json!([
            {"id": "env", "template": {"stringData": "${expand(params.env)}"}},
            {"id": "app", "template": {"spec": [
                {"hash": "${digest(expand( params.sidecar.env ))}"},
                {"other": "${expand({'a': params.a})} ${params.image}"},
            ]}},
        ]))
        .expect("manifests");
        let action = Action {
            allowed: true,
            permission: String::new(),
        };
        assert_eq!(form(&t, "shop", action).expressions, ["env", "sidecar.env"]);
    }

    fn providing(name: &str, provides: &[&str]) -> ResourceTemplate {
        serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1",
            "kind": "ResourceTemplate",
            "metadata": {"name": name},
            "spec": {
                "crd": {"group": "templates.appbahn.cloud", "kind": name, "plural": name, "version": "v1"},
                "templateVersion": "1.0.0",
                "provides": provides,
            },
        }))
        .expect("a template")
    }

    #[test]
    fn the_pickers_offer_the_slots_contracts_and_the_referenced_ones() {
        let t = webapp();
        assert_eq!(
            contracts(&t).into_iter().collect::<Vec<_>>(),
            ["*", "redis/v1", "volume/v1"]
        );
        let action = Action {
            allowed: true,
            permission: String::new(),
        };
        let json = serde_json::to_value(form(&t, "shop", action)).expect("json");
        assert_eq!(
            json["slots"],
            json!({
                "*": {"optional": false, "multiple": false},
                "cache": {"contract": "redis/v1", "optional": true, "multiple": false},
            })
        );
        assert_eq!(
            json["parameters"]["properties"]["mounts"]["items"]["properties"]["volume"]["x-appbahn-ref"],
            "volume/v1"
        );

        let all = [
            providing("Postgres", &["postgresql/v1"]),
            providing("Cache", &["redis/v1"]),
            providing("Plain", &[]),
        ];
        let names = |contract| {
            providers(&all, contract)
                .iter()
                .map(|t| t.name_any())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("redis/v1"), ["Cache"]);
        assert_eq!(names(ANY), ["Postgres", "Cache"]);
        assert!(names("volume/v1").is_empty());
    }

    #[test]
    fn a_change_is_a_merge_patch_naming_the_version_it_was_made_against() {
        let change: InstanceChange = serde_json::from_value(json!({
            "apiVersion": "templates.appbahn.cloud/v1", "kind": "Postgres",
            "metadata": {"name": "db", "namespace": "shop", "generation": 3},
            "spec": {"storage": "20Gi", "backupRetention": null},
        }))
        .expect("a change");
        assert_eq!(
            patch(&change, "42"),
            json!({
                "metadata": {"resourceVersion": "42"},
                "spec": {"storage": "20Gi", "backupRetention": null},
            })
        );
        assert_eq!(
            question("delete", "postgres.templates.appbahn.cloud", "shop").permission(),
            "delete postgres.templates.appbahn.cloud in shop"
        );
    }

    #[test]
    fn a_picker_picks_from_a_cluster_kind_or_a_generated_one() {
        let crds = vec!["postgres.templates.appbahn.cloud".to_owned()];
        assert_eq!(
            Pick::of("Secret", &crds).map(|p| p.question("shop").permission()),
            Some("list secrets in shop".to_owned())
        );
        assert_eq!(
            Pick::of("StorageClass", &[]).map(|p| p.question("shop").permission()),
            Some("list storageclasses.storage.k8s.io".to_owned())
        );
        assert_eq!(
            Pick::of("Postgres", &crds).map(|p| p.question("shop").permission()),
            Some("list postgres.templates.appbahn.cloud in shop".to_owned())
        );
        assert_eq!(Pick::of("Nothing", &[]), None);
    }

    #[test]
    fn an_object_is_of_the_generated_kind_its_api_version_and_kind_name() {
        let t = template();
        assert_eq!(
            kind_of("templates.appbahn.cloud/v1", "Postgres", [&t])
                .map(CrdIdentity::crd_name)
                .as_deref(),
            Some("postgres.templates.appbahn.cloud")
        );
        for (api_version, kind) in [
            ("v1", "Secret"),
            ("templates.appbahn.cloud/v2", "Postgres"),
            ("templates.appbahn.cloud/v1", "Cache"),
        ] {
            assert!(kind_of(api_version, kind, [&t]).is_none(), "{kind}");
        }
    }

    #[test]
    fn a_refusal_names_each_field_the_api_server_names() {
        let status: Status = serde_json::from_value(json!({
            "status": "Failure", "code": 422, "reason": "Invalid",
            "message": "Postgres.templates.appbahn.cloud \"db\" is invalid: spec.storage: Invalid value",
            "details": {"name": "db", "kind": "Postgres", "causes": [
                {"reason": "FieldValueInvalid", "message": "Invalid value: \"ten\"", "field": "spec.storage"},
            ]},
        }))
        .expect("a status");
        let refusal = Refusal::of(&status);
        assert_eq!(refusal.reason, "Invalid");
        assert_eq!(
            refusal.causes,
            [Cause {
                field: "spec.storage".into(),
                message: "Invalid value: \"ten\"".into()
            }]
        );
        let exists: Status = serde_json::from_value(json!({
            "status": "Failure", "code": 409, "reason": "AlreadyExists",
            "message": "postgres.templates.appbahn.cloud \"db\" already exists",
        }))
        .expect("a status");
        assert_eq!(Refusal::of(&exists).causes[0].field, "metadata.name");
    }
}
