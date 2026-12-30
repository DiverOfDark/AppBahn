//! Secret parameters. A parameter whose schema says `x-appbahn-secret: true`
//! holds a value, such as a password, that never sits in the instance's
//! spec, where anyone who may read the instance would see it: the generated
//! kind has no field for it, and its value comes from the instance's
//! parameters Secret, one key per parameter, named by its path, such as
//! `source.git.password`. Expressions read it as any parameter, and it
//! counts as a secret value, so it may land only in a Secret.
//!
//! A secret parameter is a string, outside lists and maps, with no default;
//! it is optional unless its object requires it. A validation rule in
//! `x-kubernetes-validations` that reads one is left out of the generated
//! kind too, as the API server never sees the value, and holds when the
//! instance renders instead: [`SecretParameters::fill`] puts the values in
//! the instance's spec and checks those rules.

use std::collections::{BTreeMap, BTreeSet};

use appbahn_api::PARAMETERS_LABEL;
use appbahn_cel::{Bindings, Env, Program, Type, Value as Cel};
use serde_json::{Map, Value};

use crate::path::{FieldPath, Step};
use crate::rejection::{Rejection, reason};
use appbahn_cel::reads_past_keys;

/// The schema keyword that marks a parameter secret.
pub const SECRET_KEYWORD: &str = "x-appbahn-secret";

/// The keywords a secret parameter's schema may use. The API server never
/// sees its value, so it checks none of the others, such as `pattern`; a
/// rule in `x-kubernetes-validations` holds when the instance renders.
const SECRET_KEYWORDS: [&str; 5] = [
    "type",
    "description",
    "title",
    SECRET_KEYWORD,
    "x-kubernetes-validations",
];

/// One secret parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretParameter {
    /// Its path in the instance's spec.
    pub path: Vec<String>,
    /// Whether its object lists it as required.
    pub required: bool,
}

impl SecretParameter {
    /// Its key in the parameters Secret: its path, joined by dots.
    pub fn key(&self) -> String {
        self.path.join(".")
    }
}

/// Whether a schema node marks a secret parameter.
fn is_secret(node: &Value) -> bool {
    node.get(SECRET_KEYWORD) == Some(&Value::Bool(true))
}

/// The secret parameters of a parameter schema, in the order of their
/// paths.
pub fn secret_parameters(parameters: &Value) -> Vec<SecretParameter> {
    let mut out = Vec::new();
    collect(parameters, &mut Vec::new(), &mut out);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn collect(node: &Value, path: &mut Vec<String>, out: &mut Vec<SecretParameter>) {
    let Some(Value::Object(props)) = node.get("properties") else {
        return;
    };
    let required = |name: &str| {
        node.get("required")
            .and_then(Value::as_array)
            .is_some_and(|r| r.iter().any(|n| n == name))
    };
    for (name, prop) in props {
        path.push(name.clone());
        if is_secret(prop) {
            out.push(SecretParameter {
                path: path.clone(),
                required: required(name),
            });
        } else {
            collect(prop, path, out);
        }
        path.pop();
    }
}

/// A validation rule that reads a secret parameter: where its schema node
/// is, the rule and its message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SecretRule {
    /// The path of its node in the instance's spec.
    pub at: Vec<String>,
    /// Its index among the node's rules.
    pub index: usize,
    pub rule: String,
    pub message: Option<String>,
}

/// Whether a read of `self`, as [`reads_past_keys`] gives it, may reach the
/// field at `relative`: the field, a field in it, or an object that holds
/// it. A key the rule computes reaches any field.
pub(crate) fn reaches(read: &[Option<String>], relative: &[String]) -> bool {
    read.iter()
        .zip(relative)
        .all(|(r, f)| r.as_ref().is_none_or(|r| r == f))
}

/// The rules of a parameter schema that read a secret parameter.
pub(crate) fn secret_rules(parameters: &Value) -> Vec<SecretRule> {
    let secret = secret_parameters(parameters);
    let mut out = Vec::new();
    rules_at(parameters, &mut Vec::new(), &secret, &mut out);
    out
}

fn rules_at(
    node: &Value,
    path: &mut Vec<String>,
    secret: &[SecretParameter],
    out: &mut Vec<SecretRule>,
) {
    let below: Vec<&[String]> = secret
        .iter()
        .filter_map(|p| p.path.strip_prefix(path.as_slice()))
        .collect();
    if below.is_empty() {
        return;
    }
    if let Some(Value::Array(rules)) = node.get("x-kubernetes-validations") {
        for (index, rule) in rules.iter().enumerate() {
            let Some(text) = rule.get("rule").and_then(Value::as_str) else {
                continue;
            };
            let reads_secret = reads_past_keys(text)
                .iter()
                .filter(|r| r.root == "self")
                .any(|r| below.iter().any(|b| reaches(&r.path, b)));
            if reads_secret {
                out.push(SecretRule {
                    at: path.clone(),
                    index,
                    rule: text.to_owned(),
                    message: rule
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                });
            }
        }
    }
    if let Some(Value::Object(props)) = node.get("properties") {
        for (name, prop) in props {
            path.push(name.clone());
            rules_at(prop, path, secret, out);
            path.pop();
        }
    }
}

/// The parameter schema the generated kind's spec is built from: without
/// the secret parameters, nor the rules that read them.
pub fn crd_parameters(parameters: &Value) -> Value {
    let mut out = parameters.clone();
    let rules = secret_rules(parameters);
    // From the last, so the indexes of a node's rules stay right.
    for rule in rules.iter().rev() {
        let node = node_mut(&mut out, &rule.at);
        if let Some(Value::Array(list)) = node.and_then(|n| n.get_mut("x-kubernetes-validations")) {
            list.remove(rule.index);
        }
    }
    for rule in &rules {
        if let Some(Value::Object(node)) = node_mut(&mut out, &rule.at)
            && node
                .get("x-kubernetes-validations")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
        {
            node.remove("x-kubernetes-validations");
        }
    }
    for parameter in secret_parameters(parameters) {
        let Some((name, parents)) = parameter.path.split_last() else {
            continue;
        };
        let Some(Value::Object(node)) = node_mut(&mut out, parents) else {
            continue;
        };
        if let Some(Value::Object(props)) = node.get_mut("properties") {
            props.remove(name);
        }
        if let Some(Value::Array(required)) = node.get_mut("required") {
            required.retain(|r| r != name.as_str());
            if required.is_empty() {
                node.remove("required");
            }
        }
    }
    out
}

/// The schema node at `path`, by properties.
fn node_mut<'a>(schema: &'a mut Value, path: &[String]) -> Option<&'a mut Value> {
    path.iter().try_fold(schema, |node, name| {
        node.get_mut("properties")?.get_mut(name)
    })
}

fn node<'a>(schema: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter()
        .try_fold(schema, |node, name| node.get("properties")?.get(name))
}

/// Whether a parameter's name can be part of a key of the parameters
/// Secret: letters, digits, `-` and `_`, as a Secret's key has, without
/// the dots that join the names of a path.
fn is_key_part(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The path of a schema node from the template's `spec`, for a rejection.
fn place(path: &[Step]) -> Vec<Step> {
    let mut at = vec![Step::from("parameters")];
    at.extend(path.iter().cloned());
    at
}

/// Checks the secret parameters of a parameter schema: each is a string
/// outside lists and maps, with no default and only the keywords AppBahn
/// checks, named so its path is a Secret's key; and each rule that reads
/// one is a `bool` over `self` with no `oldSelf`, which AppBahn checks.
pub(crate) fn check(parameters: &Value) -> Result<(), Rejection> {
    check_node(parameters, &mut Vec::new(), &mut Vec::new(), false)?;
    compile(parameters).map(|_| ())
}

fn check_node(
    node: &Value,
    at: &mut Vec<Step>,
    names: &mut Vec<String>,
    in_list: bool,
) -> Result<(), Rejection> {
    let invalid =
        |at: &[Step], m: String| Err(Rejection::new(reason::INVALID_SCHEMA, m).at(place(at)));
    let here = || {
        if names.is_empty() {
            "the parameters".to_owned()
        } else {
            format!("the parameter {}", names.join("."))
        }
    };
    if let Some(flag) = node.get(SECRET_KEYWORD) {
        if flag != &Value::Bool(true) {
            return invalid(
                at,
                format!(
                    "{} has {SECRET_KEYWORD}: {flag}; mark a secret parameter with {SECRET_KEYWORD}: true, and leave it out otherwise",
                    here()
                ),
            );
        }
        if in_list || names.is_empty() {
            return invalid(
                at,
                format!(
                    "{} is marked {SECRET_KEYWORD}, but only a field of an object may be secret, not an item of a list nor a value of a map: its key in the parameters Secret is its path",
                    here()
                ),
            );
        }
        if node.get("type").and_then(Value::as_str) != Some("string") {
            return invalid(
                at,
                format!(
                    "{} is marked {SECRET_KEYWORD}, but only a string may be secret",
                    here()
                ),
            );
        }
        if node.get("default").is_some() {
            return invalid(
                at,
                format!(
                    "{} is marked {SECRET_KEYWORD} and has a default, which every reader of the template sees; a secret parameter has none",
                    here()
                ),
            );
        }
        if let Some(key) = node
            .as_object()
            .and_then(|n| n.keys().find(|k| !SECRET_KEYWORDS.contains(&k.as_str())))
        {
            return invalid(
                at,
                format!(
                    "{} is marked {SECRET_KEYWORD} and has {key}, which nothing checks: the API server never sees a secret parameter; write the check as a rule in x-kubernetes-validations, which AppBahn checks when the instance renders",
                    here()
                ),
            );
        }
        if let Some(name) = names.iter().find(|n| !is_key_part(n)) {
            return invalid(
                at,
                format!(
                    "{} is marked {SECRET_KEYWORD}, but {name:?} cannot be part of its key in the parameters Secret, which is its path joined by dots: letters, digits, - and _ only",
                    here()
                ),
            );
        }
        return Ok(());
    }
    if let Some(Value::Object(props)) = node.get("properties") {
        for (name, prop) in props {
            at.extend([Step::from("properties"), Step::from(name)]);
            names.push(name.clone());
            check_node(prop, at, names, in_list)?;
            names.pop();
            at.truncate(at.len() - 2);
        }
    }
    for key in ["items", "additionalProperties"] {
        if let Some(child @ Value::Object(_)) = node.get(key) {
            at.push(Step::from(key));
            names.push("*".to_owned());
            check_node(child, at, names, true)?;
            names.pop();
            at.pop();
        }
    }
    Ok(())
}

/// A rule that reads a secret parameter, compiled.
pub(crate) struct CompiledRule {
    rule: SecretRule,
    self_type: Type,
    program: Program,
}

/// The rules that read a secret parameter, compiled with `self` typed by
/// their schema node.
fn compile(parameters: &Value) -> Result<Vec<CompiledRule>, Rejection> {
    let mut out = Vec::new();
    for rule in secret_rules(parameters) {
        let mut at: Vec<Step> = Vec::new();
        for name in &rule.at {
            at.extend([Step::from("properties"), Step::from(name)]);
        }
        at.extend([
            Step::from("x-kubernetes-validations"),
            Step::from(rule.index),
        ]);
        let invalid = |m: String| Rejection::new(reason::INVALID_SCHEMA, m).at(place(&at));
        let shown = FieldPath::of(&rule.at.iter().map(String::as_str).collect::<Vec<_>>());
        let here = if rule.at.is_empty() {
            "the parameters".to_owned()
        } else {
            format!("the parameter {shown}")
        };
        let Some(schema) = node(parameters, &rule.at) else {
            continue;
        };
        let fields = &schema["x-kubernetes-validations"][rule.index];
        if let Some(key) = fields.as_object().and_then(|f| {
            f.keys()
                .find(|k| !["rule", "message"].contains(&k.as_str()))
        }) {
            return Err(invalid(format!(
                "a rule of {here} reads a secret parameter, so AppBahn checks it when the instance renders, with only its rule and message; it has {key}"
            )));
        }
        if reads_past_keys(&rule.rule)
            .iter()
            .any(|r| r.root == "oldSelf")
        {
            return Err(invalid(format!(
                "a rule of {here} reads a secret parameter and oldSelf; AppBahn checks such a rule when the instance renders, which has no value before"
            )));
        }
        let self_type = Type::from_schema("self", schema);
        let env = Env::new([("self", self_type.clone())])
            .map_err(|e| invalid(format!("{here} cannot be typed for its rules: {e}")))?;
        let program = env
            .compile(&rule.rule)
            .map_err(|e| invalid(format!("a rule of {here} does not compile: {e}")))?;
        if !matches!(program.result_type(), Type::Bool | Type::Dyn) {
            return Err(invalid(format!(
                "a rule of {here} is of type {}, not bool",
                program.result_type()
            )));
        }
        out.push(CompiledRule {
            rule,
            self_type,
            program,
        });
    }
    Ok(out)
}

/// Why the values of an instance's secret parameters cannot render it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A required secret parameter has no value: its key.
    Missing(String),
    /// A rule that reads a secret parameter does not hold, or failed: where
    /// it is, and its message.
    Invalid(String),
}

/// An instance's parameters Secret, as the cluster has it.
pub struct ParametersSecret {
    /// Whether it carries the parameters label.
    pub labelled: bool,
    /// Its keys and their values.
    pub data: BTreeMap<String, Vec<u8>>,
}

/// Why an instance's parameters Secret does not give the values of its
/// secret parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unfilled {
    /// A required value is missing, or the Secret that holds it is not
    /// labelled, so its values are not read: why, and what to do.
    Missing(String),
    /// A value is not text, or a rule that reads one does not hold: why.
    Invalid(String),
}

/// A template's secret parameters and the rules that read them, ready to
/// fill an instance's spec.
pub struct SecretParameters {
    parameters: Vec<SecretParameter>,
    rules: Vec<CompiledRule>,
}

impl SecretParameters {
    /// Those of a checked parameter schema.
    pub(crate) fn new(parameters: &Value) -> Result<SecretParameters, Rejection> {
        Ok(SecretParameters {
            parameters: secret_parameters(parameters),
            rules: compile(parameters)?,
        })
    }

    /// The secret parameters, in the order of their paths.
    pub fn list(&self) -> &[SecretParameter] {
        &self.parameters
    }

    /// The instance with each secret parameter's value from `values`, by
    /// key, at its path in the spec: only where its object is in the spec,
    /// as the template reads nothing else under an object left out. A value
    /// no secret parameter names is not read. Then each rule that reads a
    /// secret parameter must hold, where its object is.
    pub fn fill(
        &self,
        instance: &Value,
        values: &BTreeMap<String, String>,
    ) -> Result<Value, Refused> {
        let mut out = instance.clone();
        if !out.get("spec").is_some_and(Value::is_object) {
            out["spec"] = Value::Object(Map::new());
        }
        let spec = &mut out["spec"];
        for parameter in &self.parameters {
            let Some((name, parents)) = parameter.path.split_last() else {
                continue;
            };
            let parent = parents.iter().try_fold(&mut *spec, |v, k| v.get_mut(k));
            let Some(Value::Object(parent)) = parent else {
                continue;
            };
            match values.get(&parameter.key()) {
                Some(value) => {
                    parent.insert(name.clone(), Value::String(value.clone()));
                }
                None if parameter.required => return Err(Refused::Missing(parameter.key())),
                None => {
                    parent.remove(name);
                }
            }
        }
        for compiled in &self.rules {
            let rule = &compiled.rule;
            let Some(node) = rule.at.iter().try_fold(&*spec, |v, k| v.get(k)) else {
                continue;
            };
            let shown = if rule.at.is_empty() {
                "the parameters".to_owned()
            } else {
                rule.at.join(".")
            };
            let failed = || {
                Refused::Invalid(format!(
                    "{shown}: the rule {:?} cannot be checked; its error is not shown because it reads a secret parameter",
                    rule.rule
                ))
            };
            let value = Cel::from_json(&compiled.self_type, node).map_err(|_| failed())?;
            match compiled.program.eval(&Bindings::new().with("self", value)) {
                Ok(Cel::Bool(true)) => {}
                Ok(Cel::Bool(false)) => {
                    return Err(Refused::Invalid(format!(
                        "{shown}: {}",
                        rule.message
                            .clone()
                            .unwrap_or_else(|| format!("the rule {:?} does not hold", rule.rule))
                    )));
                }
                _ => return Err(failed()),
            }
        }
        Ok(out)
    }

    /// The instance with the values of its secret parameters from its
    /// parameters Secret `name`, as [`fill`](Self::fill) puts them, given
    /// the Secret when it exists. The Secret is read only while it carries
    /// the parameters label, and only the keys that name a secret parameter;
    /// one that exists without the label holds the instance back while it
    /// has such a key, so a forgotten label shows.
    pub fn fill_from(
        &self,
        instance: &Value,
        name: &str,
        secret: Option<&ParametersSecret>,
    ) -> Result<Value, Unfilled> {
        let label = format!("{PARAMETERS_LABEL}: \"true\"");
        let keys: BTreeSet<String> = self.parameters.iter().map(SecretParameter::key).collect();
        let labelled = secret.is_some_and(|s| s.labelled);
        let unlabelled = |why: String| {
            Unfilled::Missing(format!(
                "{why}; label it: kubectl label secret {name} {PARAMETERS_LABEL}=true"
            ))
        };
        let mut values = BTreeMap::new();
        if let Some(secret) = secret {
            let held = secret.data.iter().filter(|(k, _)| keys.contains(*k));
            if labelled {
                for (key, bytes) in held {
                    let Ok(text) = String::from_utf8(bytes.clone()) else {
                        return Err(Unfilled::Invalid(format!(
                            "the key {key} of the parameters Secret {name} is not UTF-8 text"
                        )));
                    };
                    values.insert(key.clone(), text);
                }
            } else {
                let held: Vec<&str> = held.map(|(k, _)| k.as_str()).collect();
                if !held.is_empty() {
                    return Err(unlabelled(format!(
                        "the Secret {name} holds the secret parameter {}, but is not labelled {label}, so AppBahn does not read it",
                        held.join(", ")
                    )));
                }
            }
        }
        self.fill(instance, &values).map_err(|refused| match refused {
            Refused::Missing(key) if secret.is_none() => Unfilled::Missing(format!(
                "the parameters Secret {name} does not exist; create it, labelled {label}, with the key {key}, which the template requires"
            )),
            Refused::Missing(key) if !labelled => unlabelled(format!(
                "the Secret {name} is not labelled {label}, so AppBahn does not read the key {key}, which the template requires"
            )),
            Refused::Missing(key) => Unfilled::Missing(format!(
                "the parameters Secret {name} has no key {key}, which the template requires"
            )),
            Refused::Invalid(message) => Unfilled::Invalid(message),
        })
    }

    /// The instance without its secret parameters' values: as the API server
    /// has it.
    pub fn strip(&self, instance: &Value) -> Value {
        let mut out = instance.clone();
        for parameter in &self.parameters {
            let mut path = vec!["spec"];
            path.extend(parameter.path.iter().map(String::as_str));
            FieldPath::of(&path).remove(&mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({"type": "object", "properties": {
            "password": {"type": "string", SECRET_KEYWORD: true},
            "source": {"type": "object", "required": ["url", "token"], "properties": {
                "url": {"type": "string"},
                "token": {"type": "string", SECRET_KEYWORD: true, "description": "A token."},
                "note": {"type": "string"},
            }, "x-kubernetes-validations": [
                {"rule": "self.url != ''", "message": "a URL"},
                {"rule": "!has(self.token) || self.url.startsWith('https://')", "message": "a token goes over https"},
            ]},
        }})
    }

    #[test]
    fn secret_parameters_are_found_with_whether_they_are_required() {
        let found = secret_parameters(&schema());
        assert_eq!(
            found,
            [
                SecretParameter {
                    path: vec!["password".into()],
                    required: false
                },
                SecretParameter {
                    path: vec!["source".into(), "token".into()],
                    required: true
                },
            ]
        );
        assert_eq!(found[1].key(), "source.token");
    }

    #[test]
    fn the_generated_kind_has_neither_secret_parameters_nor_the_rules_that_read_them() {
        assert_eq!(
            crd_parameters(&schema()),
            json!({"type": "object", "properties": {
                "source": {"type": "object", "required": ["url"], "properties": {
                    "url": {"type": "string"},
                    "note": {"type": "string"},
                }, "x-kubernetes-validations": [{"rule": "self.url != ''", "message": "a URL"}]},
            }})
        );
    }

    #[test]
    fn values_land_where_their_object_is_and_rules_that_read_them_hold() {
        let secret = SecretParameters::new(&schema()).expect("compiled");
        let values: BTreeMap<String, String> = [
            ("password".to_owned(), "pw".to_owned()),
            ("source.token".to_owned(), "t".to_owned()),
            ("unknown".to_owned(), "x".to_owned()),
        ]
        .into();
        let instance = json!({"metadata": {"name": "a"}, "spec": {"source": {"url": "https://x"}}});
        let filled = secret.fill(&instance, &values).expect("filled");
        assert_eq!(
            filled["spec"],
            json!({"password": "pw", "source": {"url": "https://x", "token": "t"}})
        );
        assert_eq!(secret.strip(&filled), instance);

        // Without its object, a required one is not needed.
        let bare = json!({"spec": {}});
        assert_eq!(
            secret.fill(&bare, &BTreeMap::new()).expect("filled")["spec"],
            json!({})
        );
        assert_eq!(
            secret.fill(&instance, &BTreeMap::new()),
            Err(Refused::Missing("source.token".to_owned()))
        );
        let http = json!({"spec": {"source": {"url": "http://x"}}});
        assert_eq!(
            secret.fill(&http, &values),
            Err(Refused::Invalid(
                "source: a token goes over https".to_owned()
            ))
        );
    }

    #[test]
    fn the_parameters_secret_is_read_while_labelled_and_its_values_are_text() {
        let secret = SecretParameters::new(&schema()).expect("compiled");
        let instance = json!({"spec": {"source": {"url": "https://x"}}});
        let with = |labelled: bool, token: &[u8]| ParametersSecret {
            labelled,
            data: [("source.token".to_owned(), token.to_vec())].into(),
        };
        let filled = secret
            .fill_from(&instance, "p", Some(&with(true, b"t")))
            .expect("filled");
        assert_eq!(filled["spec"]["source"]["token"], "t");

        // Unlabelled, it is not read, and the refusal says how to label it.
        let hint = "; label it: kubectl label secret p appbahn.cloud/parameters=true";
        assert_eq!(
            secret.fill_from(&instance, "p", Some(&with(false, b"t"))),
            Err(Unfilled::Missing(format!(
                "the Secret p holds the secret parameter source.token, but is not labelled appbahn.cloud/parameters: \"true\", so AppBahn does not read it{hint}"
            )))
        );
        let empty = ParametersSecret {
            labelled: false,
            data: BTreeMap::new(),
        };
        assert_eq!(
            secret.fill_from(&instance, "p", Some(&empty)),
            Err(Unfilled::Missing(format!(
                "the Secret p is not labelled appbahn.cloud/parameters: \"true\", so AppBahn does not read the key source.token, which the template requires{hint}"
            )))
        );

        // A value that is not UTF-8 is refused, not mangled.
        assert_eq!(
            secret.fill_from(&instance, "p", Some(&with(true, b"t\xff"))),
            Err(Unfilled::Invalid(
                "the key source.token of the parameters Secret p is not UTF-8 text".to_owned()
            ))
        );
    }

    #[test]
    fn a_secret_parameter_is_a_string_field_without_a_default_or_unchecked_keywords() {
        let refused = |parameter: Value, needle: &str| {
            let schema = json!({"type": "object", "properties": {
                "list": {"type": "array", "items": {"type": "object", "properties": {"pw": parameter.clone()}}},
                "plain": parameter,
            }});
            let r = check(&schema).expect_err("refused");
            assert_eq!(r.reason, reason::INVALID_SCHEMA);
            assert!(r.message.contains(needle), "{needle}: {r}");
        };
        refused(
            json!({"type": "string", SECRET_KEYWORD: true}),
            "not an item of a list",
        );
        let one = |p: Value| json!({"type": "object", "properties": {"pw": p}});
        for (parameter, needle) in [
            (
                json!({"type": "integer", SECRET_KEYWORD: true}),
                "only a string",
            ),
            (
                json!({"type": "string", SECRET_KEYWORD: true, "default": "x"}),
                "has a default",
            ),
            (
                json!({"type": "string", SECRET_KEYWORD: true, "pattern": "x"}),
                "has pattern",
            ),
            (
                json!({"type": "string", SECRET_KEYWORD: "yes"}),
                "x-appbahn-secret: true",
            ),
        ] {
            let r = check(&one(parameter)).expect_err("refused");
            assert_eq!(r.reason, reason::INVALID_SCHEMA);
            assert!(r.message.contains(needle), "{needle}: {r}");
        }
        let map = json!({"type": "object", "properties": {"m": {"type": "object",
            "additionalProperties": {"type": "string", SECRET_KEYWORD: true}}}});
        assert!(check(&map).is_err());
        let dotted = json!({"type": "object", "properties": {"a.b": {"type": "string", SECRET_KEYWORD: true}}});
        assert!(
            check(&dotted)
                .expect_err("refused")
                .message
                .contains("\"a.b\"")
        );
        check(&schema()).expect("accepted");
    }

    #[test]
    fn a_rule_that_reads_a_secret_parameter_compiles_without_old_self() {
        let with_rule = |rule: Value| {
            json!({"type": "object", "properties": {
                "pw": {"type": "string", SECRET_KEYWORD: true},
                "n": {"type": "integer"},
            }, "x-kubernetes-validations": [rule]})
        };
        check(&with_rule(json!({"rule": "!has(self.pw) || self.n > 0"}))).expect("accepted");
        for (rule, needle) in [
            (json!({"rule": "self.pw == oldSelf.pw"}), "oldSelf"),
            (json!({"rule": "self.pw.size()"}), "not bool"),
            (json!({"rule": "self.pw.nope()"}), "does not compile"),
            (
                json!({"rule": "has(self.pw)", "messageExpression": "self.pw"}),
                "messageExpression",
            ),
        ] {
            let r = check(&with_rule(rule)).expect_err("refused");
            assert_eq!(r.reason, reason::INVALID_SCHEMA);
            assert!(r.message.contains(needle), "{needle}: {r}");
        }
        // A rule that reads only plain fields stays the API server's.
        let plain = with_rule(json!({"rule": "self.n > 0"}));
        assert!(secret_rules(&plain).is_empty());
        assert_eq!(
            crd_parameters(&plain)["x-kubernetes-validations"][0]["rule"],
            "self.n > 0"
        );
    }
}
