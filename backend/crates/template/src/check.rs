//! The check a template passes before its CRD is generated or updated: the
//! kind's identity and the CRDs it requires are well formed, the parameter
//! schema is a structural schema with no reserved names, every manifest has
//! an id and well-formed yields, every expression type-checks against the parameters and the
//! manifests and calls only functions of the template language, a manifest
//! with `forEach` lists items from the instance's own spec and gives each a
//! key, no manifests read each other in a cycle, the outputs are well formed,
//! the slots are well formed and their mappings read only their own slot,
//! random values fill only fields whose value can be kept, and no secret
//! value lands outside a Secret. Whether the template has the
//! outputs its contracts require, and reads only the keys its slots'
//! contracts give, is checked with the contracts, by
//! [`crate::check_contracts`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use appbahn_api::{
    ANY_SLOT, ContractRef, ContractSpec, CrdIdentity, GROUP, Manifest, RBAC_GROUP, RESERVED_FIELDS,
    ResourceTemplateSpec, is_dns_label, is_version,
};
use appbahn_cel::{Env, Program, Type};
use serde_json::{Value, json};

use crate::path::{FieldPath, Step, at, show, strings};
use crate::refs::{self, REFS};
use crate::render::RANDOM_FUNCTION;
use crate::secrets::{self, SECRET_FUNCTION};
use crate::slots::{self, DEPS};

/// Why a template was not accepted: the `reason` of its `Accepted=False`
/// condition, a message naming the fault, and where in the template it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejection {
    /// A CamelCase reason, such as `ReservedParameter`.
    pub reason: &'static str,
    /// What is wrong and where.
    pub message: String,
    /// The path to the fault from the template's `spec`, such as
    /// `manifests[0].template.data.size`; empty for the whole template.
    pub at: Vec<Step>,
}

impl Rejection {
    /// A rejection of the whole template.
    pub fn new(reason: &'static str, message: impl Into<String>) -> Rejection {
        Rejection {
            reason,
            message: message.into(),
            at: Vec::new(),
        }
    }

    /// The same rejection, at `at` from the template's `spec`.
    #[must_use]
    pub fn at(mut self, at: Vec<Step>) -> Rejection {
        self.at = at;
        self
    }

    /// The same rejection, with `prefix` before the path it has.
    #[must_use]
    pub fn within(mut self, prefix: &[Step]) -> Rejection {
        let mut at = prefix.to_vec();
        at.append(&mut self.at);
        self.at = at;
        self
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.reason, self.message)
    }
}

impl std::error::Error for Rejection {}

/// The reasons a check gives.
pub mod reason {
    /// The group, kind, plural or version is malformed.
    pub const INVALID_CRD: &str = "InvalidCRD";
    /// The parameter schema is not a structural OpenAPI v3 schema.
    pub const INVALID_SCHEMA: &str = "InvalidSchema";
    /// A parameter has the name of a field the platform reserves.
    pub const RESERVED_PARAMETER: &str = "ReservedParameter";
    /// A manifest has no usable id, or is not an object with a kind.
    pub const INVALID_MANIFEST: &str = "InvalidManifest";
    /// An expression names a manifest id no manifest has.
    pub const UNKNOWN_MANIFEST: &str = "UnknownManifest";
    /// An expression does not parse or does not type-check.
    pub const INVALID_EXPRESSION: &str = "InvalidExpression";
    /// An expression calls a function the template language does not have.
    pub const UNKNOWN_FUNCTION: &str = "UnknownFunction";
    /// Manifests read each other in a cycle, so none can be applied first.
    pub const REFERENCE_CYCLE: &str = "ReferenceCycle";
    /// A manifest's `forEach` or `key` is wrong: a list read from another
    /// object, a `forEach` without a `key`, or `each` outside a `forEach`.
    pub const INVALID_FOR_EACH: &str = "InvalidForEach";
    /// An output's key cannot be a Secret's key.
    pub const INVALID_OUTPUT: &str = "InvalidOutput";
    /// A condition's type is malformed or the controller's own, or its
    /// expression does not give text.
    pub const INVALID_CONDITION: &str = "InvalidCondition";
    /// A `provides` entry is not `<name>/<version>`, or two share a name.
    pub const INVALID_CONTRACT: &str = "InvalidContract";
    /// The template provides a contract no `Contract` object defines.
    pub const UNKNOWN_CONTRACT: &str = "UnknownContract";
    /// The template provides a contract but has no output for one of its
    /// keys.
    pub const MISSING_OUTPUT: &str = "MissingOutput";
    /// A secret value lands outside a Secret: in a ConfigMap, an annotation
    /// or a spec, or a secret output reads a value kept outside one.
    pub const SECRET_OUTSIDE_SECRET: &str = "SecretOutsideSecret";
    /// An entry of `requiredCRDs` is malformed, listed twice, or names the
    /// template's own kind.
    pub const INVALID_REQUIREMENT: &str = "InvalidRequirement";
    /// A slot's name or contract is malformed.
    pub const INVALID_SLOT: &str = "InvalidSlot";
    /// An expression reads an output key the slot's contract does not
    /// define.
    pub const UNKNOWN_OUTPUT: &str = "UnknownOutput";
    /// A manifest's `includeWhen` is not one `bool` expression over the
    /// instance's own spec and its slots, or another expression reads a
    /// manifest with `includeWhen`.
    pub const INVALID_INCLUDE_WHEN: &str = "InvalidIncludeWhen";
    /// `restoreFrom` names a path that is not `volume`, `snapshot` or
    /// `backup`, names one twice, or names `backup` without a slot
    /// `backup` to restore from.
    pub const INVALID_RESTORE_FROM: &str = "InvalidRestoreFrom";
    /// `deletionPolicies` names a policy twice.
    pub const INVALID_DELETION_POLICIES: &str = "InvalidDeletionPolicies";
    /// A UI hint names no parameter, a widget that does not exist, or a
    /// widget that does not fit its parameter's type.
    pub const INVALID_HINTS: &str = "InvalidHints";
    /// An entry of `observes` is not `<group>/<Kind>`, is listed twice, or
    /// names a kind the UI may not read: one of the core group, such as
    /// `Secret`, or of RBAC.
    pub const INVALID_OBSERVES: &str = "InvalidObserves";
}

/// The names expressions always see; no manifest may take them.
const VARIABLES: [&str; 5] = ["params", "resource", "each", DEPS, REFS];

/// The conditions the controller reports on every instance itself; a
/// template's own conditions may not take their types.
const CONDITIONS: [&str; 5] = [
    appbahn_api::REQUIREMENTS_MET,
    appbahn_api::DEPENDENCIES_READY,
    appbahn_api::RENDERED,
    appbahn_api::READY,
    appbahn_api::DATA_PROTECTED,
];

/// The keywords a parameter schema may use: the OpenAPI v3 subset of a CRD's
/// structural schema, the mark of a secret parameter, and `x-appbahn-ref`,
/// which the generated kind's schema leaves out.
const KEYWORDS: [&str; 33] = [
    "type",
    "format",
    "title",
    "description",
    "example",
    "default",
    "enum",
    "nullable",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "minLength",
    "maxLength",
    "pattern",
    "minItems",
    "maxItems",
    "uniqueItems",
    "minProperties",
    "maxProperties",
    "x-kubernetes-preserve-unknown-fields",
    "x-kubernetes-int-or-string",
    "x-kubernetes-list-type",
    "x-kubernetes-list-map-keys",
    "x-kubernetes-map-type",
    "x-kubernetes-validations",
    refs::EXTENSION,
    crate::parameters::SECRET_KEYWORD,
];

/// The fields of a validation rule in `x-kubernetes-validations`.
const RULE_FIELDS: [&str; 6] = [
    "rule",
    "message",
    "messageExpression",
    "reason",
    "fieldPath",
    "optionalOldSelf",
];

/// What a passing check yields: the parameter schema the generated kind's
/// spec is built from.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    /// The parameters' schema, an object; empty when the template has none.
    pub parameters: Value,
}

/// Checks a template, and returns the first fault found.
pub fn check(spec: &ResourceTemplateSpec) -> Result<Checked, Rejection> {
    check_identity(&spec.crd)?;
    check_requirements(spec)?;
    check_observes(spec)?;
    let parameters = spec
        .parameters
        .clone()
        .unwrap_or_else(|| json!({"type": "object"}));
    check_schema(&[Step::from("parameters")], &parameters, true)?;
    crate::parameters::check(&parameters)?;
    if let Some(Value::Object(props)) = parameters.get("properties")
        && let Some(name) = RESERVED_FIELDS.iter().find(|f| props.contains_key(**f))
    {
        return Err(Rejection::new(
            reason::RESERVED_PARAMETER,
            format!("the parameter {name:?} has the name of a field the platform reserves"),
        )
        .at(at!["parameters", "properties", *name]));
    }
    check_manifests(spec)?;
    check_slots(spec)?;
    crate::adopt::check(spec)?;
    crate::storage::check(spec)?;
    crate::hints::check(spec, &parameters)?;
    check_expressions(spec, &parameters)?;
    check_outputs(spec, &parameters)?;
    check_included(spec)?;
    check_conditions(spec, &parameters)?;
    order(spec)?;
    secrets::check(spec)?;
    crate::tenancy::check(spec)?;
    Ok(Checked { parameters })
}

fn check_identity(crd: &CrdIdentity) -> Result<(), Rejection> {
    let invalid =
        |field: &str, m: String| Err(Rejection::new(reason::INVALID_CRD, m).at(at!["crd", field]));
    if !is_dns_subdomain(&crd.group) || !crd.group.contains('.') {
        return invalid(
            "group",
            format!(
                "crd.group {:?} is not a DNS name with at least one dot",
                crd.group
            ),
        );
    }
    if crd.group == GROUP {
        return invalid(
            "group",
            format!(
                "crd.group {:?} holds the platform's own kinds; use a group of its own, such as templates.{GROUP}",
                crd.group
            ),
        );
    }
    if !is_kind(&crd.kind) {
        return invalid(
            "kind",
            format!(
                "crd.kind {:?} is not a CamelCase name starting with a capital letter",
                crd.kind
            ),
        );
    }
    if !is_dns_label(&crd.plural) {
        return invalid(
            "plural",
            format!("crd.plural {:?} is not a lowercase DNS label", crd.plural),
        );
    }
    if !is_version(&crd.version) {
        return invalid(
            "version",
            format!(
                "crd.version {:?} is not a Kubernetes API version such as v1 or v1beta2",
                crd.version
            ),
        );
    }
    Ok(())
}

/// Checks `requiredCRDs`: each names a kind in a group and version, once,
/// and not the template's own.
fn check_requirements(spec: &ResourceTemplateSpec) -> Result<(), Rejection> {
    let mut seen = BTreeSet::new();
    for (i, required) in spec.required_crds.iter().enumerate() {
        let invalid = |field: &str, m: String| {
            Err(Rejection::new(reason::INVALID_REQUIREMENT, m).at(at!["requiredCRDs", i, field]))
        };
        let well_formed = required.group_version().is_some_and(|(group, version)| {
            is_dns_subdomain(group) && group.contains('.') && is_version(version)
        });
        if !well_formed {
            return invalid(
                "apiVersion",
                format!(
                    "requiredCRDs[{i}].apiVersion {:?} is not a group and version such as postgresql.cnpg.io/v1; built-in kinds need no entry",
                    required.api_version
                ),
            );
        }
        if !is_kind(&required.kind) {
            return invalid(
                "kind",
                format!(
                    "requiredCRDs[{i}].kind {:?} is not a CamelCase name starting with a capital letter",
                    required.kind
                ),
            );
        }
        if !seen.insert(required) {
            return invalid("kind", format!("requiredCRDs[{i}] lists {required} twice"));
        }
        let own = &spec.crd;
        if required.group_version() == Some((own.group.as_str(), own.version.as_str()))
            && required.kind == own.kind
        {
            return invalid(
                "kind",
                format!("requiredCRDs[{i}] lists {required}, the kind the template generates"),
            );
        }
    }
    Ok(())
}

/// Checks `observes`: each entry names a kind of a named group, once, and
/// no kind the UI may not read.
fn check_observes(spec: &ResourceTemplateSpec) -> Result<(), Rejection> {
    for (i, entry) in spec.observes.iter().enumerate() {
        let invalid =
            |m: String| Err(Rejection::new(reason::INVALID_OBSERVES, m).at(at!["observes", i]));
        if let Err(why) = observed(entry) {
            return invalid(format!("observes[{i}] {entry:?} {why}"));
        }
        if spec.observes[..i].contains(entry) {
            return invalid(format!("observes[{i}] lists {entry} twice"));
        }
    }
    Ok(())
}

/// The group and kind of an entry of `observes`, `<group>/<Kind>`, or why
/// it cannot be one: it is malformed, or names a Secret, a kind of the core
/// group or of RBAC, which the UI never reads for a template.
pub fn observed(entry: &str) -> Result<(&str, &str), String> {
    let secret = entry
        .rsplit('/')
        .next()
        .is_some_and(|kind| matches!(kind.to_ascii_lowercase().as_str(), "secret" | "secrets"));
    if secret {
        return Err("names Secrets, which the UI never reads".to_owned());
    }
    let Some((group, kind)) = appbahn_api::observed_kind(entry) else {
        return Err(
            "is not a group and kind such as core.strimzi.io/StrimziPodSet; kinds of the core group cannot be observed".to_owned(),
        );
    };
    if matches!(group, "core" | "v1") {
        return Err("names a kind of the core group, which cannot be observed".to_owned());
    }
    if !is_dns_subdomain(group) {
        return Err(format!(
            "names the group {group:?}, which is not a DNS name"
        ));
    }
    if group == RBAC_GROUP {
        return Err("names a kind of RBAC, which cannot be observed".to_owned());
    }
    if !is_kind(kind) {
        return Err(format!(
            "names the kind {kind:?}, which is not a CamelCase name starting with a capital letter"
        ));
    }
    Ok((group, kind))
}

/// A CamelCase kind starting with a capital letter.
fn is_kind(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_alphanumeric())
        && s.len() <= 63
}

fn is_dns_subdomain(s: &str) -> bool {
    s.len() <= 253 && s.split('.').all(is_dns_label)
}

/// Checks one node of a parameter schema, at `path`, and its children.
fn check_schema(path: &[Step], schema: &Value, root: bool) -> Result<(), Rejection> {
    let here = show(path);
    let invalid = |m: String| Err(Rejection::new(reason::INVALID_SCHEMA, m).at(path.to_vec()));
    let invalid_at = |key: &str, m: String| {
        let mut at = path.to_vec();
        at.push(Step::from(key));
        Err(Rejection::new(reason::INVALID_SCHEMA, m).at(at))
    };
    let child = |steps: &[&str]| {
        let mut at = path.to_vec();
        at.extend(steps.iter().map(|s| Step::from(*s)));
        at
    };
    let Value::Object(node) = schema else {
        return invalid(format!("{here} is not a schema object"));
    };
    if let Some(key) = node.keys().find(|k| !KEYWORDS.contains(&k.as_str())) {
        return invalid_at(
            key,
            format!("{here} uses {key:?}, which a CRD schema does not allow"),
        );
    }
    let flag = |k: &str| node.get(k) == Some(&Value::Bool(true));
    let untyped =
        flag("x-kubernetes-int-or-string") || flag("x-kubernetes-preserve-unknown-fields");
    let ty = match node.get("type") {
        None if untyped => None,
        None => return invalid(format!("{here} has no type")),
        Some(Value::String(t))
            if ["object", "array", "string", "integer", "number", "boolean"]
                .contains(&t.as_str()) =>
        {
            Some(t.as_str())
        }
        Some(t) => return invalid_at("type", format!("{here} has the unknown type {t}")),
    };
    if root && ty != Some("object") {
        return invalid(format!("{here} must have type: object"));
    }
    for k in ["description", "title", "format", "pattern"] {
        if node.get(k).is_some_and(|v| !v.is_string()) {
            return invalid_at(k, format!("{here}.{k} is not a string"));
        }
    }
    if node.get("enum").is_some_and(|v| !v.is_array()) {
        return invalid_at("enum", format!("{here}.enum is not a list"));
    }
    if let Some(rules) = node.get("x-kubernetes-validations") {
        check_rules(&child(&["x-kubernetes-validations"]), &here, rules)?;
    }
    if let Err(m) = refs::check_node(node, &here) {
        return invalid_at(refs::EXTENSION, m);
    }
    match node.get("properties") {
        None => {}
        Some(Value::Object(props)) => {
            if ty != Some("object") {
                return invalid(format!("{here} has properties but is not of type object"));
            }
            for (name, prop) in props {
                if name.is_empty() {
                    return invalid_at(
                        "properties",
                        format!("{here} has a property with an empty name"),
                    );
                }
                check_schema(&child(&["properties", name]), prop, false)?;
            }
        }
        Some(_) => {
            return invalid_at(
                "properties",
                format!("{here}.properties is not a map of schemas"),
            );
        }
    }
    if let Some(required) = node.get("required") {
        let props = node.get("properties").and_then(Value::as_object);
        let Some(names) = required.as_array() else {
            return invalid_at("required", format!("{here}.required is not a list"));
        };
        for (i, name) in names.iter().enumerate() {
            match name.as_str() {
                Some(n) if props.is_some_and(|p| p.contains_key(n)) => {}
                _ => {
                    let mut at = child(&["required"]);
                    at.push(Step::Index(i));
                    return Err(Rejection::new(
                        reason::INVALID_SCHEMA,
                        format!("{here}.required names {name}, which is not one of its properties"),
                    )
                    .at(at));
                }
            }
        }
    }
    match node.get("additionalProperties") {
        None => {}
        Some(extra @ Value::Object(_)) => {
            if node.contains_key("properties") {
                return invalid_at(
                    "additionalProperties",
                    format!("{here} has both properties and additionalProperties"),
                );
            }
            check_schema(&child(&["additionalProperties"]), extra, false)?;
        }
        Some(_) => {
            return invalid_at(
                "additionalProperties",
                format!(
                    "{here}.additionalProperties must be a schema; for any fields, use x-kubernetes-preserve-unknown-fields"
                ),
            );
        }
    }
    match (ty, node.get("items")) {
        (Some("array"), None) => invalid(format!("{here} is an array without items")),
        (Some("array"), Some(items)) => check_schema(&child(&["items"]), items, false),
        (_, Some(_)) => invalid_at(
            "items",
            format!("{here} has items but is not of type array"),
        ),
        _ => Ok(()),
    }
}

/// Checks the validation rules of the schema at `here`: a list of rules,
/// each a CEL expression over `self`, and `oldSelf` for a rule that
/// compares a write with the value before, with the fields of a CRD's
/// validation rule. The API server compiles them when it gets the
/// generated CRD.
fn check_rules(path: &[Step], here: &str, rules: &Value) -> Result<(), Rejection> {
    let invalid = |at: Vec<Step>, m: String| {
        let mut full = path.to_vec();
        full.extend(at);
        Err(Rejection::new(reason::INVALID_SCHEMA, m).at(full))
    };
    let Some(rules) = rules.as_array() else {
        return invalid(
            Vec::new(),
            format!("{here}.x-kubernetes-validations is not a list"),
        );
    };
    for (i, rule) in rules.iter().enumerate() {
        let place = format!("{here}.x-kubernetes-validations[{i}]");
        let Some(fields) = rule.as_object() else {
            return invalid(at![i], format!("{place} is not a rule object"));
        };
        if let Some(key) = fields.keys().find(|k| !RULE_FIELDS.contains(&k.as_str())) {
            return invalid(
                at![i, key.as_str()],
                format!("{place} has {key:?}, which a validation rule does not have"),
            );
        }
        if !fields
            .get("rule")
            .and_then(Value::as_str)
            .is_some_and(|r| !r.trim().is_empty())
        {
            return invalid(at![i], format!("{place} has no rule"));
        }
        for key in ["message", "messageExpression", "reason", "fieldPath"] {
            if fields.get(key).is_some_and(|v| !v.is_string()) {
                return invalid(at![i, key], format!("{place}.{key} is not a string"));
            }
        }
        if fields
            .get("optionalOldSelf")
            .is_some_and(|v| !v.is_boolean())
        {
            return invalid(
                at![i, "optionalOldSelf"],
                format!("{place}.optionalOldSelf is not a bool"),
            );
        }
    }
    Ok(())
}

/// Checks each manifest's id and shape, and returns the ids.
fn check_manifests(spec: &ResourceTemplateSpec) -> Result<BTreeSet<String>, Rejection> {
    let mut ids = BTreeSet::new();
    for (i, manifest) in spec.manifests.iter().enumerate() {
        let invalid = |at: Vec<Step>, m: String| {
            let mut path = at!["manifests", i];
            path.extend(at);
            Err(Rejection::new(reason::INVALID_MANIFEST, m).at(path))
        };
        let id = &manifest.id;
        if !is_identifier(id) {
            return invalid(
                at!["id"],
                format!(
                    "manifests[{i}].id {id:?} is not a name expressions can use: letters, digits and _, starting with a letter"
                ),
            );
        }
        if VARIABLES.contains(&id.as_str()) {
            return invalid(
                at!["id"],
                format!("manifests[{i}].id {id:?} is taken by a variable every expression sees"),
            );
        }
        if !ids.insert(id.clone()) {
            return invalid(at!["id"], format!("manifests[{i}].id {id:?} is used twice"));
        }
        let Value::Object(object) = &manifest.template else {
            return invalid(
                at!["template"],
                format!("manifest {id:?} has no object as its template"),
            );
        };
        for field in ["apiVersion", "kind"] {
            match object.get(field) {
                Some(Value::String(s)) if !s.is_empty() && !s.contains("${") => {}
                found => {
                    let at = if found.is_some() {
                        at!["template", field]
                    } else {
                        at!["template"]
                    };
                    return invalid(
                        at,
                        format!(
                            "manifest {id:?} has no {field}; it must be a plain string, without expressions"
                        ),
                    );
                }
            }
        }
        for (j, path) in manifest.yields.iter().enumerate() {
            if let Err(e) = FieldPath::parse(path) {
                return invalid(at!["yields", j], format!("manifest {id:?} yields {e}"));
            }
        }
        for (j, path) in manifest.inline_secrets.iter().enumerate() {
            if let Err(e) = FieldPath::parse(path) {
                return invalid(
                    at!["inlineSecrets", j],
                    format!("manifest {id:?} inlineSecrets {e}"),
                );
            }
        }
    }
    Ok(ids)
}

fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Checks each slot: its name and its contract. The slot `*`, which
/// takes resources of any name, may leave out its contract, is no list,
/// and is the template's only slot.
fn check_slots(spec: &ResourceTemplateSpec) -> Result<(), Rejection> {
    for (slot, declared) in &spec.requires {
        let invalid = |at: Vec<Step>, m: String| {
            let mut path = at!["requires", slot];
            path.extend(at);
            Rejection::new(reason::INVALID_SLOT, m).at(path)
        };
        let any = slot == ANY_SLOT;
        if !any && !slots::is_name(slot) {
            return Err(invalid(
                Vec::new(),
                format!(
                    "the slot {slot:?} is not a slot name: a lowercase letter, then lowercase letters and digits, or * for any name"
                ),
            ));
        }
        if any && let Some(other) = spec.requires.keys().find(|k| *k != ANY_SLOT) {
            return Err(invalid(
                Vec::new(),
                format!(
                    "the slot * takes resources of any name, so it is the only slot; the slot {other:?} would share its names"
                ),
            ));
        }
        if any && declared.multiple {
            return Err(invalid(
                at!["multiple"],
                "the slot * takes any number of resources already, each under its own name; it is no list".to_owned(),
            ));
        }
        match &declared.contract {
            Some(contract) => {
                ContractRef::parse(contract)
                    .map_err(|m| invalid(at!["contract"], format!("slot {slot:?} requires {m}")))?;
            }
            None if !any => {
                return Err(invalid(
                    at!["contract"],
                    format!("slot {slot:?} names no contract; only the slot * may leave it out"),
                ));
            }
            None => {}
        }
    }
    Ok(())
}

/// Checks the slots against their contracts, found with `find` by
/// `Contract` object name: each slot's contract exists, every expression
/// that reads a slot's outputs reads a key its contract defines, and a
/// secret key lands only where a secret value may, never in a `forEach`'s
/// key.
pub(crate) fn check_requires<'c>(
    spec: &ResourceTemplateSpec,
    find: impl Fn(&str) -> Option<&'c ContractSpec>,
) -> Result<(), Rejection> {
    let mut contracts: BTreeMap<&str, (ContractRef, &ContractSpec)> = BTreeMap::new();
    for (slot, declared) in &spec.requires {
        let here = at!["requires", slot, "contract"];
        // The slot `*` without a contract reads any key, each secret.
        let Some(contract) = &declared.contract else {
            continue;
        };
        let contract = ContractRef::parse(contract).map_err(|m| {
            Rejection::new(reason::INVALID_SLOT, format!("slot {slot:?} requires {m}"))
                .at(here.clone())
        })?;
        let Some(found) = find(&contract.object_name()) else {
            return Err(Rejection::new(
                reason::UNKNOWN_CONTRACT,
                format!(
                    "the slot {slot:?} requires {contract}, but there is no Contract {}",
                    contract.object_name()
                ),
            )
            .at(here));
        };
        contracts.insert(slot, (contract, found));
    }
    // The contracts of the reference parameters, by their text.
    let parameters = spec.parameters.clone().unwrap_or(Value::Null);
    let mut referenced: BTreeMap<String, &ContractSpec> = BTreeMap::new();
    for declared in refs::declared(&parameters) {
        let mut here = at!["parameters"];
        here.extend(declared.schema_path().into_iter().map(Step::from));
        here.push(Step::from(refs::EXTENSION));
        let found = ContractRef::parse(&declared.contract)
            .ok()
            .and_then(|c| find(&c.object_name()));
        let Some(found) = found else {
            return Err(Rejection::new(
                reason::UNKNOWN_CONTRACT,
                format!(
                    "the parameter {} references {}, but there is no Contract of it",
                    declared.path(),
                    declared.contract
                ),
            )
            .at(here));
        };
        referenced.insert(declared.contract.clone(), found);
    }
    let reference_names: BTreeSet<String> = referenced.keys().cloned().collect();
    // A slot of a name not the template's is one of the slot `*`.
    let of = |slot: &str| -> &str {
        match spec.requires.get_key_value(slot) {
            Some((name, _)) => name,
            None => ANY_SLOT,
        }
    };
    let unknown = |place: &str, slot: &str, key: &str, at: Vec<Step>| {
        let (contract, _) = &contracts[of(slot)];
        Rejection::new(
            reason::UNKNOWN_OUTPUT,
            format!(
                "{place} reads the output {key:?} of the slot {slot:?}, but its contract {contract} defines no such key"
            ),
        )
        .at(at)
    };
    let defines = |slot: &str, key: &str| {
        contracts
            .get(of(slot))
            .is_none_or(|(_, c)| c.keys.iter().any(|k| k.name == key))
    };
    // The slot and key a read of `deps` names, when it names a key.
    let key_of = |path: &[String]| -> Option<(String, String)> {
        let slot = path.first()?;
        let declared = slots::declared(&spec.requires, slot)?;
        match path.get(if declared.multiple { 2 } else { 1 }..)? {
            [field, key, ..] if field == "outputs" => Some((slot.clone(), key.clone())),
            _ => None,
        }
    };
    // A read of `refs` names a contract a parameter references, and a key
    // it defines.
    let check_refs = |place: &str, expr: &str, at: &Vec<Step>| {
        for read in appbahn_cel::reads_past_keys(expr) {
            if read.root != REFS {
                continue;
            }
            let Some(Some(contract)) = read.path.first() else {
                continue;
            };
            let Some(found) = referenced.get(contract) else {
                return Err(Rejection::new(
                    reason::UNKNOWN_OUTPUT,
                    format!(
                        "{place} reads refs[{contract:?}], but no parameter references {contract} with {}",
                        refs::EXTENSION
                    ),
                )
                .at(at.clone()));
            };
            if let [_, _, Some(field), Some(key), ..] = read.path.as_slice()
                && field == "outputs"
                && !found.keys.iter().any(|k| &k.name == key)
            {
                return Err(Rejection::new(
                    reason::UNKNOWN_OUTPUT,
                    format!(
                        "{place} reads the output {key:?} of refs[{contract:?}], but the contract defines no such key"
                    ),
                )
                .at(at.clone()));
            }
        }
        Ok(())
    };
    let check_expr = |place: &str, expr: &str, each: Option<&str>, at: Vec<Step>| {
        check_refs(place, expr, &at)?;
        for (root, path) in appbahn_cel::reads(expr) {
            let named = match (root, each) {
                (DEPS, _) => key_of(&path),
                ("each", Some(slot)) => match path.as_slice() {
                    [field, key, ..] if field == "outputs" => Some((slot.to_owned(), key.clone())),
                    _ => None,
                },
                _ => None,
            };
            if let Some((slot, key)) = named
                && !defines(&slot, &key)
            {
                return Err(unknown(place, &slot, &key, at));
            }
        }
        Ok(())
    };
    for (i, manifest) in spec.manifests.iter().enumerate() {
        let each = slot_of(manifest);
        let within = at!["manifests", i];
        for found in manifest_expressions(manifest).map_err(|r| r.within(&within))? {
            let mut at = within.clone();
            at.extend(found.at.clone());
            check_expr(&found.place, &found.expr, each.as_deref(), at)?;
        }
        if let Some(key) = &manifest.key {
            for expr in expressions(key).unwrap_or_default() {
                let place = format!("manifest {:?} key", manifest.id);
                check_expr(&place, expr, each.as_deref(), at!["manifests", i, "key"])?;
            }
        }
        if let Some(include) = &manifest.include_when {
            for expr in expressions(include).unwrap_or_default() {
                let place = format!("manifest {:?} includeWhen", manifest.id);
                check_expr(&place, expr, None, at!["manifests", i, "includeWhen"])?;
            }
        }
    }
    for (key, text) in &spec.outputs {
        for expr in expressions(text).unwrap_or_default() {
            check_expr(&format!("output {key:?}"), expr, None, at!["outputs", key])?;
        }
    }
    if let Some(text) = &spec.outputs_from {
        for expr in expressions(text).unwrap_or_default() {
            check_expr(OUTPUTS_FROM, expr, None, at![OUTPUTS_FROM])?;
        }
    }
    if let Some(ready) = &spec.ready_when {
        for expr in expressions(ready).unwrap_or_default() {
            check_expr("readyWhen", expr, None, at!["readyWhen"])?;
        }
    }
    for (type_, text) in &spec.conditions {
        for expr in expressions(text).unwrap_or_default() {
            let place = format!("condition {type_:?}");
            check_expr(&place, expr, None, at!["conditions", type_])?;
        }
    }
    // A read of a slot's outputs is secret when it reads a key the
    // contract marks secret, or the whole outputs, which hold one.
    let secret = |slot: &str, key: Option<&String>| {
        // What the slot `*` gives without a contract may be secret.
        let hit = contracts.get(slot).is_none_or(|(_, c)| {
            c.keys
                .iter()
                .any(|k| k.secret && key.is_none_or(|key| &k.name == key))
        });
        hit.then(|| match key {
            Some(key) => format!("the output {key:?} of the slot {slot:?}"),
            None => format!("the outputs of the slot {slot:?}"),
        })
    };
    // A read that may reach a secret output, by a list slot's entry `each`
    // when there is one.
    // A read of a referenced resource's outputs is secret the same way.
    let secret_ref = |contract: &str, key: Option<&String>| {
        let keys = &referenced.get(contract)?.keys;
        let hit = keys
            .iter()
            .any(|k| k.secret && key.is_none_or(|key| &k.name == key));
        hit.then(|| match key {
            Some(key) => format!("the output {key:?} of refs[{contract:?}]"),
            None => format!("the outputs of refs[{contract:?}]"),
        })
    };
    let secret_reached = |each: Option<&str>, read: &appbahn_cel::Read| {
        slots::reached(&spec.requires, each, read)
            .into_iter()
            .find_map(|(slot, key)| secret(&slot, key.as_ref()))
            .or_else(|| {
                refs::reached(&reference_names, read)
                    .into_iter()
                    .find_map(|(contract, key)| secret_ref(&contract, key.as_ref()))
            })
    };
    let secret_read = |manifest: &Manifest, read: &appbahn_cel::Read| {
        secret_reached(slot_of(manifest).as_deref(), read)
    };
    secrets::check_reads(spec, secret_read)?;
    for (type_, text) in &spec.conditions {
        for expr in expressions(text).unwrap_or_default() {
            let read = appbahn_cel::reads_past_keys(expr);
            if let Some(source) = read.iter().find_map(|r| secret_reached(None, r)) {
                return Err(Rejection::new(
                    reason::SECRET_OUTSIDE_SECRET,
                    format!(
                        "condition {type_:?} reads a secret value, read from {source}; {SHOWN}"
                    ),
                )
                .at(at!["conditions", type_]));
            }
        }
    }
    // A key names its object in the instance's status and in an annotation.
    for (i, manifest) in spec.manifests.iter().enumerate() {
        let Some(key) = &manifest.key else {
            continue;
        };
        for expr in expressions(key).unwrap_or_default() {
            let read = appbahn_cel::reads_past_keys(expr);
            if let Some(source) = read.iter().find_map(|r| secret_read(manifest, r)) {
                return Err(Rejection::new(
                    reason::SECRET_OUTSIDE_SECRET,
                    format!(
                        "manifest {:?} key reads a secret value, read from {source}; a key names its object in the instance's status and in an annotation, so it never reads a secret value",
                        manifest.id
                    ),
                )
                .at(at!["manifests", i, "key"]));
            }
        }
    }
    Ok(())
}

/// The list slot a manifest's `forEach` renders the entries of, if it does:
/// `topics` for `forEach: ${deps.topics}`.
pub(crate) fn slot_of(manifest: &Manifest) -> Option<String> {
    let list = manifest.for_each.as_deref()?;
    let exprs = expressions(list).ok()?;
    let [expr] = exprs.as_slice() else {
        return None;
    };
    expr.trim()
        .strip_prefix(DEPS)?
        .strip_prefix('.')
        .map(str::to_owned)
}

/// Type-checks every expression in the manifests and in `readyWhen`.
fn check_expressions(spec: &ResourceTemplateSpec, parameters: &Value) -> Result<(), Rejection> {
    let vars = environment(parameters, spec)?;
    let env = &vars.env;
    for (i, manifest) in spec.manifests.iter().enumerate() {
        let within = at!["manifests", i];
        let items = for_each(&vars, manifest).map_err(|r| r.within(&within))?;
        include_when(&vars, manifest).map_err(|r| r.within(&within))?;
        let env = items.as_ref().map_or(env, |i| &i.env);
        random_fields(manifest).map_err(|r| r.within(&within))?;
        for found in manifest_expressions(manifest).map_err(|r| r.within(&within))? {
            compile(env, &found.place, &found.expr)
                .map_err(|r| r.at(found.at.clone()).within(&within))?;
        }
    }
    if let Some(ready) = &spec.ready_when {
        let invalid =
            |m: String| Rejection::new(reason::INVALID_EXPRESSION, m).at(at!["readyWhen"]);
        let expr = one_expression(ready, "readyWhen").map_err(invalid)?;
        if is_call(expr, SECRET_FUNCTION) {
            return Err(invalid(
                "readyWhen reads secret(); only manifests and outputs may read Secrets".to_owned(),
            ));
        }
        if is_call(expr, RANDOM_FUNCTION) {
            return Err(invalid(format!(
                "readyWhen calls {RANDOM_FUNCTION}(): {KEPT}; readyWhen must give the same value on every render"
            )));
        }
        let ty = compile(env, "readyWhen", expr).map_err(|r| r.at(at!["readyWhen"]))?;
        if !matches!(ty, Type::Bool | Type::Dyn) {
            return Err(invalid(format!("readyWhen is of type {ty}, not bool")));
        }
    }
    Ok(())
}

/// Why a random value may fill only a manifest's field.
const KEPT: &str = "it fills a field of a manifest's object, whose value is drawn when the object is created and kept on every later render";

/// The fields of a manifest's object that a random value fills, as the
/// template writes them: each is drawn once and kept, so it must be a
/// field of maps from the object's root, never inside a list, whose items
/// cannot be kept, and in a Secret a key of `stringData`, not all of it. A
/// rejection's path is from the manifest.
pub(crate) fn random_fields(manifest: &Manifest) -> Result<Vec<FieldPath>, Rejection> {
    let id = &manifest.id;
    let mut out = Vec::new();
    for (path, text) in strings(&manifest.template) {
        let exprs = expressions(&text).unwrap_or_default();
        if !exprs.iter().any(|e| is_call(e, RANDOM_FUNCTION)) {
            continue;
        }
        let mut at = at!["template"];
        at.extend(path.iter().cloned());
        let refuse = |m: String| {
            Rejection::new(
                reason::INVALID_EXPRESSION,
                format!(
                    "manifest {id:?} at {} calls {RANDOM_FUNCTION}(): {KEPT}; {m}",
                    show(&path)
                ),
            )
            .at(at.clone())
        };
        let keys: Option<Vec<&str>> = path
            .iter()
            .map(|s| match s {
                Step::Key(k) => Some(k.as_str()),
                Step::Index(_) => None,
            })
            .collect();
        let Some(keys) = keys else {
            return Err(refuse(
                "an item of a list cannot be kept, so give the value a field outside lists"
                    .to_owned(),
            ));
        };
        if secrets::is_secret(manifest) && keys == ["stringData"] {
            return Err(refuse(
                "give each key of stringData its own field, such as stringData.password".to_owned(),
            ));
        }
        out.push(FieldPath::of(&keys));
    }
    Ok(out)
}

/// Checks the contracts the template names and its outputs: each
/// `provides` entry is `<name>/<version>` and no two share a name, since
/// their binding Secrets would; each output's key can be a Secret's key, other than `type`, which holds
/// the contract's name; and each output's expressions type-check, a whole
/// one to a value that can be written as text.
fn check_outputs(spec: &ResourceTemplateSpec, parameters: &Value) -> Result<(), Rejection> {
    let mut names = BTreeSet::new();
    for (i, text) in spec.provides.iter().enumerate() {
        let contract = ContractRef::parse(text).map_err(|m| {
            Rejection::new(reason::INVALID_CONTRACT, format!("provides {m}")).at(at!["provides", i])
        })?;
        if !names.insert(contract.name.clone()) {
            return Err(Rejection::new(
                reason::INVALID_CONTRACT,
                format!(
                    "provides {:?} twice; each contract's binding Secret is named after it, so one template provides one version of it",
                    contract.name
                ),
            )
            .at(at!["provides", i]));
        }
    }
    let vars = environment(parameters, spec)?;
    for (key, text) in &spec.outputs {
        let here = at!["outputs", key];
        let invalid = |m: String| Rejection::new(reason::INVALID_OUTPUT, m).at(here.clone());
        let valid = !key.is_empty()
            && key.len() <= 253
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        if !valid {
            return Err(invalid(format!(
                "the output {key:?} cannot be a Secret's key: letters, digits, -, _ and . only"
            )));
        }
        if key == "type" {
            return Err(invalid(
                "the output \"type\" is reserved: the binding Secret's type key holds the contract's name".to_owned(),
            ));
        }
        let place = format!("output {key:?}");
        let exprs = expressions(text).map_err(|m| {
            Rejection::new(reason::INVALID_EXPRESSION, format!("{place}: {m}")).at(here.clone())
        })?;
        for expr in &exprs {
            if is_call(expr, RANDOM_FUNCTION) {
                return Err(invalid(format!(
                    "{place} calls {RANDOM_FUNCTION}(): {KEPT}; an output must give the same value on every render, so it reads a generated value from its Secret with {SECRET_FUNCTION}()"
                )));
            }
            let ty = compile(&vars.env, &place, expr).map_err(|r| r.at(here.clone()))?;
            let whole = text.len() == expr.len() + 3;
            if whole && matches!(ty, Type::List(_) | Type::Map(..) | Type::Object(_)) {
                return Err(Rejection::new(
                    reason::INVALID_EXPRESSION,
                    format!("{place} is of type {ty}; an output is text, a number or a bool"),
                )
                .at(here));
            }
        }
    }
    if let Some(text) = &spec.outputs_from {
        check_outputs_from(&vars, text)?;
    }
    Ok(())
}

/// The field whose expression gives outputs the template cannot list.
pub(crate) const OUTPUTS_FROM: &str = "outputsFrom";

/// Checks `outputsFrom`: one expression, `${…}`, that draws no random
/// value and gives a map from text to text, numbers or bools.
fn check_outputs_from(vars: &Variables, text: &str) -> Result<(), Rejection> {
    let invalid = |m: String| Rejection::new(reason::INVALID_OUTPUT, m).at(at![OUTPUTS_FROM]);
    let expr = one_expression(text, OUTPUTS_FROM).map_err(invalid)?;
    if is_call(expr, RANDOM_FUNCTION) {
        return Err(invalid(format!(
            "{OUTPUTS_FROM} calls {RANDOM_FUNCTION}(): {KEPT}; outputs must give the same value on every render"
        )));
    }
    let ty = compile(&vars.env, OUTPUTS_FROM, expr).map_err(|r| r.at(at![OUTPUTS_FROM]))?;
    let text_like = |t: &Type| {
        matches!(
            t,
            Type::String | Type::Int | Type::Uint | Type::Double | Type::Bool | Type::Dyn
        )
    };
    match &ty {
        Type::Dyn => Ok(()),
        Type::Map(key, value) if matches!(**key, Type::String | Type::Dyn) && text_like(value) => {
            Ok(())
        }
        _ => Err(invalid(format!(
            "{OUTPUTS_FROM} is of type {ty}; it gives a map from each output's key to its text"
        ))),
    }
}

/// Why a condition reads no secret value.
const SHOWN: &str =
    "a condition's message is shown in the instance's status, so it never reads a secret value";

/// Checks the template's own conditions: each type a condition type of
/// its own, such as `DomainNotVerified`, and its expression one that gives
/// text and reads no secret value. Whether it reads a slot's secret output
/// takes the slot's contract, so [`check_requires`] checks that.
fn check_conditions(spec: &ResourceTemplateSpec, parameters: &Value) -> Result<(), Rejection> {
    if spec.conditions.is_empty() {
        return Ok(());
    }
    let vars = environment(parameters, spec)?;
    let tracer = secrets::Tracer::new(spec);
    for (type_, text) in &spec.conditions {
        let here = at!["conditions", type_];
        let invalid = |m: String| Rejection::new(reason::INVALID_CONDITION, m).at(here.clone());
        if !is_kind(type_) {
            return Err(invalid(format!(
                "the condition {type_:?} is not a condition type: letters and digits, starting with a capital, such as DomainNotVerified"
            )));
        }
        if CONDITIONS.contains(&type_.as_str()) {
            return Err(invalid(format!(
                "the condition {type_:?} is one the controller reports itself"
            )));
        }
        let place = format!("condition {type_:?}");
        let expr = one_expression(text, &place).map_err(invalid)?;
        if let Some(source) = tracer.source(expr) {
            return Err(Rejection::new(
                reason::SECRET_OUTSIDE_SECRET,
                format!("{place} reads a secret value, read from {source}; {SHOWN}"),
            )
            .at(here));
        }
        if is_call(expr, RANDOM_FUNCTION) {
            return Err(invalid(format!(
                "{place} calls {RANDOM_FUNCTION}(): {KEPT}; a condition must give the same value on every render"
            )));
        }
        let ty = compile(&vars.env, &place, expr).map_err(|r| r.at(here.clone()))?;
        if !matches!(ty, Type::String | Type::Dyn) {
            return Err(invalid(format!("{place} is of type {ty}, not string")));
        }
    }
    Ok(())
}

/// The types of the variables expressions see: the instance's parameters
/// as `params`, the instance itself as `resource`, what fills its slots as
/// `deps`, the resources its reference parameters name as `refs`, and each
/// manifest by its id: its object, or for a manifest with
/// `forEach` a map from each key to its object.
pub(crate) struct Variables {
    pub params: Type,
    pub resource: Type,
    pub deps: Type,
    /// Every variable of `env`.
    vars: Vec<(String, Type)>,
    pub env: Env,
    /// What `forEach`, `key` and `includeWhen` see: `params`, `resource`
    /// without its status, `deps`, which only a `forEach` over a list slot
    /// reads, and `refs`, which neither reads.
    spec_only: Vec<(String, Type)>,
    /// The manifest ids.
    ids: BTreeSet<String>,
    /// The list slots.
    lists: BTreeSet<String>,
}

/// The variables expressions see, for these checked parameters and the
/// template's slots and manifests.
pub(crate) fn environment(
    parameters: &Value,
    template: &ResourceTemplateSpec,
) -> Result<Variables, Rejection> {
    let (requires, manifests) = (&template.requires, &template.manifests);
    let spec = crate::spec_schema(parameters, template);
    let resource = json!({
        "type": "object",
        "properties": {
            "spec": spec,
            "status": appbahn_api::generated_status_schema(),
        },
    });
    let own = json!({"type": "object", "properties": {"spec": spec}});
    let params = Type::from_schema("params", parameters);
    let resource = Type::from_resource_schema("resource", &resource);
    let deps = slots::deps_type(requires, |_| None);
    let references = refs::refs_type();
    let spec_only = vec![
        ("params".to_owned(), params.clone()),
        (
            "resource".to_owned(),
            Type::from_resource_schema("resource", &own),
        ),
        (DEPS.to_owned(), deps.clone()),
        (REFS.to_owned(), references.clone()),
    ];
    let mut vars = vec![
        ("params".to_owned(), params.clone()),
        ("resource".to_owned(), resource.clone()),
        (DEPS.to_owned(), deps.clone()),
        (REFS.to_owned(), references),
    ];
    vars.extend(manifests.iter().map(|m| {
        let ty = if m.for_each.is_some() {
            Type::Map(Box::new(Type::String), Box::new(Type::Dyn))
        } else {
            Type::Dyn
        };
        (m.id.clone(), ty)
    }));
    let schema = |e: appbahn_cel::EnvError| {
        Rejection::new(reason::INVALID_SCHEMA, e.to_string()).at(at!["parameters"])
    };
    let env = Env::new(vars.clone())
        .and_then(|e| e.with_lookup(SECRET_FUNCTION))
        .and_then(|e| e.with_random(RANDOM_FUNCTION))
        .and_then(crate::mapping::with_functions)
        .map_err(schema)?;
    Ok(Variables {
        params,
        resource,
        deps,
        vars,
        env,
        spec_only,
        ids: manifests.iter().map(|m| m.id.clone()).collect(),
        lists: requires
            .iter()
            .filter(|(_, s)| s.multiple)
            .map(|(name, _)| name.clone())
            .collect(),
    })
}

/// A manifest's `forEach`, compiled: the list, the key, and the variables
/// its object's expressions see, `each` among them.
pub(crate) struct ForEach {
    /// The list's expression, without its `${…}`.
    pub list: String,
    pub list_program: Program,
    /// The list the expression starts from: when it is absent, the
    /// manifest has no items, but any other failure is an error.
    pub source: Source,
    /// The key, as written: text with expressions.
    pub key: String,
    /// Each expression of the key's program, by its text.
    pub key_programs: BTreeMap<String, Program>,
    /// The variables of the manifest's object: every other variable, and
    /// `each`.
    pub env: Env,
}

/// The list a `forEach` expression starts from.
pub(crate) enum Source {
    /// The expression is a field path, such as `params.topics`.
    Itself,
    /// The field path the expression transforms, such as `params.topics`
    /// in `params.topics.filter(t, t.enabled)`.
    Path(Program),
    /// The expression starts from no field path.
    Unknown,
}

/// The field path at the start of a `forEach` expression, and whether it is
/// the whole expression: `params.topics` in `params.topics.map(t, t.name)`.
fn source_path(expr: &str) -> Option<(&str, bool)> {
    let expr = expr.trim();
    let end = expr
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .unwrap_or(expr.len());
    let mut path = &expr[..end];
    if end < expr.len() && expr[end..].trim_start().starts_with('(') {
        // The last name is a function's, not a field's.
        path = path.rsplit_once('.').map_or("", |(p, _)| p);
    }
    let valid = !path.is_empty()
        && path.contains('.')
        && path.split('.').all(|part| {
            part.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        });
    valid.then_some((path, path.len() == expr.len()))
}

/// Checks and compiles a manifest's `forEach` and `key`: `None` for a
/// manifest without them. A rejection's path is from the manifest.
pub(crate) fn for_each(
    vars: &Variables,
    manifest: &Manifest,
) -> Result<Option<ForEach>, Rejection> {
    let id = &manifest.id;
    let invalid = |field: &str, m: String| {
        Rejection::new(reason::INVALID_FOR_EACH, format!("manifest {id:?} {m}")).at(at![field])
    };
    let (list, key) = match (&manifest.for_each, &manifest.key) {
        (None, None) => return Ok(None),
        (Some(list), Some(key)) => (list, key),
        (Some(_), None) => {
            return Err(invalid(
                "forEach",
                "has forEach but no key; give each item's object a stable identity, such as key: ${each.name}".to_owned(),
            ));
        }
        (None, Some(_)) => return Err(invalid("key", "has a key but no forEach".to_owned())),
    };
    let expr = one_expression(list, "forEach").map_err(|m| invalid("forEach", m))?;
    let own_spec = |place: &str, expr: &str| -> Result<(), Rejection> {
        if is_call(expr, SECRET_FUNCTION) {
            return Err(invalid(
                place,
                format!("{place} reads secret(): items come from the instance's own spec"),
            ));
        }
        if is_call(expr, RANDOM_FUNCTION) {
            return Err(invalid(
                place,
                format!(
                    "{place} calls {RANDOM_FUNCTION}(): {KEPT}; {place} must give the same value on every render"
                ),
            ));
        }
        if let Some(other) = roots(expr).into_iter().find(|r| vars.ids.contains(r)) {
            return Err(invalid(
                place,
                format!(
                    "{place} reads {other:?}: items come from the instance's own spec, never from another object, so every object to render is known when the instance is applied"
                ),
            ));
        }
        let over_slot = place == "forEach"
            && expr
                .trim()
                .strip_prefix("deps.")
                .is_some_and(|slot| vars.lists.contains(slot));
        if roots(expr).contains(DEPS) && !over_slot {
            return Err(invalid(
                place,
                format!(
                    "{place} reads deps: a forEach over a slot is ${{deps.<slot>}} of a list slot, whose entries the instance names, and a key reads only each"
                ),
            ));
        }
        if roots(expr).contains(REFS) {
            return Err(invalid(
                place,
                format!(
                    "{place} reads refs: items come from the instance's own spec, such as the list parameter that holds the references, and a key reads only each"
                ),
            ));
        }
        Ok(())
    };
    own_spec("forEach", expr)?;
    let spec_only = Env::new(vars.spec_only.clone())
        .map_err(|e| Rejection::new(reason::INVALID_SCHEMA, e.to_string()).at(at!["forEach"]))?;
    let list_program = program(&spec_only, &format!("manifest {id:?} forEach"), expr)
        .map_err(|r| Rejection::new(reason::INVALID_FOR_EACH, r.message).at(at!["forEach"]))?;
    let source = match source_path(expr) {
        Some((_, true)) => Source::Itself,
        Some((path, false)) => spec_only
            .compile(path)
            .map_or(Source::Unknown, Source::Path),
        None => Source::Unknown,
    };
    let each = match list_program.result_type() {
        Type::List(item) => (**item).clone(),
        // The entries of a list slot, by name.
        Type::Map(_, entry) if slot_of(manifest).is_some() => (**entry).clone(),
        Type::Dyn => Type::Dyn,
        other => {
            return Err(invalid(
                "forEach",
                format!("forEach gives {other}, not a list"),
            ));
        }
    };
    let with_each = |base: &[(String, Type)]| {
        let mut all = base.to_vec();
        all.push(("each".to_owned(), each.clone()));
        Env::new(all)
            .and_then(|e| e.with_lookup(SECRET_FUNCTION))
            .and_then(|e| e.with_random(RANDOM_FUNCTION))
            .and_then(crate::mapping::with_functions)
            .map_err(|e| invalid("forEach", format!("forEach: {e}")))
    };
    let key_env = with_each(&vars.spec_only)?;
    let key_exprs = expressions(key).map_err(|m| invalid("key", format!("key: {m}")))?;
    if key_exprs.is_empty() {
        return Err(invalid(
            "key",
            "key has no expression; it must read each, such as ${each.name}".to_owned(),
        ));
    }
    if !key_exprs.iter().any(|e| roots(e).contains("each")) {
        return Err(invalid(
            "key",
            "key does not read each, so items cannot have keys of their own".to_owned(),
        ));
    }
    let mut key_programs = BTreeMap::new();
    for e in &key_exprs {
        own_spec("key", e)?;
        let p = program(&key_env, &format!("manifest {id:?} key"), e)
            .map_err(|r| Rejection::new(reason::INVALID_FOR_EACH, r.message).at(at!["key"]))?;
        if key.trim().len() == e.len() + 3 && !matches!(p.result_type(), Type::String | Type::Dyn) {
            return Err(invalid(
                "key",
                format!("key is of type {}, not string", p.result_type()),
            ));
        }
        key_programs.insert((*e).to_owned(), p);
    }
    Ok(Some(ForEach {
        list: (*expr).to_owned(),
        list_program,
        source,
        key: key.clone(),
        key_programs,
        env: with_each(&vars.vars)?,
    }))
}

/// Checks and compiles a manifest's `includeWhen`: `None` for a manifest
/// without one. It is one expression of type `bool` over what `forEach`
/// sees, the instance's own spec and its slots, so whether an object is
/// rendered is known before anything is applied. A rejection's path is
/// from the manifest.
pub(crate) fn include_when(
    vars: &Variables,
    manifest: &Manifest,
) -> Result<Option<Program>, Rejection> {
    let Some(text) = &manifest.include_when else {
        return Ok(None);
    };
    let id = &manifest.id;
    let invalid = |m: String| {
        Rejection::new(reason::INVALID_INCLUDE_WHEN, format!("manifest {id:?} {m}"))
            .at(at!["includeWhen"])
    };
    let expr = one_expression(text, "includeWhen").map_err(invalid)?;
    if is_call(expr, SECRET_FUNCTION) {
        return Err(invalid(
            "includeWhen reads secret(); it reads only the instance's own spec and its slots"
                .to_owned(),
        ));
    }
    if is_call(expr, RANDOM_FUNCTION) {
        return Err(invalid(format!(
            "includeWhen calls {RANDOM_FUNCTION}(): {KEPT}; includeWhen must give the same value on every render"
        )));
    }
    if let Some(other) = roots(expr).into_iter().find(|r| vars.ids.contains(r)) {
        return Err(invalid(format!(
            "includeWhen reads {other:?}: whether a manifest renders comes from the instance's own spec and its slots, never from another object"
        )));
    }
    let env = Env::new(vars.spec_only.clone()).map_err(|e| {
        Rejection::new(reason::INVALID_SCHEMA, e.to_string()).at(at!["includeWhen"])
    })?;
    let compiled = program(&env, &format!("manifest {id:?} includeWhen"), expr)
        .map_err(|r| r.at(at!["includeWhen"]))?;
    if !matches!(compiled.result_type(), Type::Bool | Type::Dyn) {
        return Err(invalid(format!(
            "includeWhen is of type {}, not bool",
            compiled.result_type()
        )));
    }
    Ok(Some(compiled))
}

/// Checks that no expression reads a manifest with `includeWhen`: while
/// its condition does not hold it has no object to read.
fn check_included(spec: &ResourceTemplateSpec) -> Result<(), Rejection> {
    let conditional: BTreeSet<&str> = spec
        .manifests
        .iter()
        .filter(|m| m.include_when.is_some())
        .map(|m| m.id.as_str())
        .collect();
    if conditional.is_empty() {
        return Ok(());
    }
    let refused = |place: &str, id: &str, at: Vec<Step>| {
        Err(Rejection::new(
            reason::INVALID_INCLUDE_WHEN,
            format!(
                "{place} reads {id:?}, which renders only while its includeWhen holds; nothing may read a manifest with includeWhen"
            ),
        )
        .at(at))
    };
    for (i, read) in reads(spec)?.iter().enumerate() {
        if let Some(id) = read.iter().find(|r| conditional.contains(r.as_str())) {
            let place = format!("manifest {:?}", spec.manifests[i].id);
            return refused(&place, id, at!["manifests", i]);
        }
    }
    let texts = spec
        .ready_when
        .iter()
        .map(|t| ("readyWhen".to_owned(), t, at!["readyWhen"]))
        .chain(
            spec.outputs
                .iter()
                .map(|(k, t)| (format!("output {k:?}"), t, at!["outputs", k])),
        )
        .chain(
            spec.outputs_from
                .iter()
                .map(|t| (OUTPUTS_FROM.to_owned(), t, at![OUTPUTS_FROM])),
        );
    for (place, text, at) in texts {
        for expr in expressions(text).unwrap_or_default() {
            if let Some(id) = roots(expr)
                .into_iter()
                .find(|r| conditional.contains(r.as_str()))
            {
                return refused(&place, &id, at);
            }
        }
    }
    Ok(())
}

/// Compiles one expression into its program.
pub(crate) fn program(env: &Env, place: &str, expr: &str) -> Result<Program, Rejection> {
    match env.compile(expr) {
        Ok(program) => Ok(program),
        Err(error) => {
            let unknown = error.issues().iter().find_map(|issue| {
                let name = issue.message().strip_prefix("undeclared reference to '")?;
                Some(name.split('\'').next().unwrap_or(name).to_owned())
            });
            Err(match unknown {
                Some(name) if name == "each" && !is_call(expr, &name) => Rejection::new(
                    reason::INVALID_FOR_EACH,
                    format!(
                        "{place}: ${{{expr}}} reads each, which only a manifest with forEach has"
                    ),
                ),
                Some(name) if is_call(expr, &name) => Rejection::new(
                    reason::UNKNOWN_FUNCTION,
                    format!(
                        "{place}: ${{{expr}}} calls {name}(), which is not a function of the template language"
                    ),
                ),
                Some(name) => Rejection::new(
                    reason::UNKNOWN_MANIFEST,
                    format!(
                        "{place}: ${{{expr}}} reads {name:?}, which is neither params, resource nor a manifest id"
                    ),
                ),
                None => {
                    let faults: Vec<_> = error.issues().iter().map(|i| i.message()).collect();
                    Rejection::new(
                        reason::INVALID_EXPRESSION,
                        format!("{place}: ${{{expr}}}: {}", faults.join("; ")),
                    )
                }
            })
        }
    }
}

/// Compiles one expression, and returns its type.
fn compile(env: &Env, place: &str, expr: &str) -> Result<Type, Rejection> {
    program(env, place, expr).map(|p| p.result_type().clone())
}

/// Whether `name` is called in the expression: `name(` or `.name(`.
pub(crate) fn is_call(expr: &str, name: &str) -> bool {
    expr.match_indices(name).any(|(at, _)| {
        let before = expr[..at].chars().next_back();
        let after = expr[at + name.len()..].trim_start();
        !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') && after.starts_with('(')
    })
}

/// The variables an expression reads, so `db.status.ready` reads `db` and
/// `params.db` does not. A macro's own variable is not one: in
/// `params.names.map(db, db)` the `db` is each name. An expression that does
/// not parse reads every identifier outside quoted strings that does not
/// follow a dot.
pub fn roots(expr: &str) -> BTreeSet<String> {
    appbahn_cel::free_variables(expr)
        .unwrap_or_else(|| lexical_roots(expr).into_iter().map(str::to_owned).collect())
}

fn lexical_roots(expr: &str) -> BTreeSet<&str> {
    let bytes = expr.as_bytes();
    let mut out = BTreeSet::new();
    let mut after_dot = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\'' | b'"' => {
                i = appbahn_cel::skip_quoted(bytes, i);
                after_dot = false;
            }
            b'.' => {
                after_dot = true;
                i += 1;
            }
            b'0'..=b'9' => {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.') {
                    i += 1;
                }
                after_dot = false;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let word = &expr[start..i];
                let prefix = matches!(bytes.get(i), Some(b'\'' | b'"'))
                    && [
                        "r", "R", "b", "B", "rb", "br", "RB", "BR", "Rb", "rB", "bR", "Br",
                    ]
                    .contains(&word);
                if !after_dot && !prefix {
                    out.insert(word);
                }
                after_dot = false;
            }
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            _ => {
                after_dot = false;
                i += 1;
            }
        }
    }
    out
}

/// An expression of a manifest, and where it is.
pub(crate) struct Found {
    /// Where, for messages: `manifest "db" at spec.storage.size`.
    pub place: String,
    /// The expression, without its `${…}`.
    pub expr: String,
    /// The path to its string, from the manifest.
    pub at: Vec<Step>,
}

/// Every expression of a manifest, with the place it is at. A rejection's
/// path is from the manifest.
pub(crate) fn manifest_expressions(
    manifest: &appbahn_api::Manifest,
) -> Result<Vec<Found>, Rejection> {
    let mut out = Vec::new();
    for (path, text) in strings(&manifest.template) {
        let place = if path.is_empty() {
            format!("manifest {:?}", manifest.id)
        } else {
            format!("manifest {:?} at {}", manifest.id, show(&path))
        };
        let mut at = at!["template"];
        at.extend(path);
        for expr in expressions(&text).map_err(|m| {
            Rejection::new(reason::INVALID_EXPRESSION, format!("{place}: {m}")).at(at.clone())
        })? {
            out.push(Found {
                place: place.clone(),
                expr: expr.to_owned(),
                at: at.clone(),
            });
        }
    }
    Ok(out)
}

/// The manifest ids each manifest reads, by index.
pub(crate) fn reads(spec: &ResourceTemplateSpec) -> Result<Vec<BTreeSet<String>>, Rejection> {
    let ids: BTreeSet<&str> = spec.manifests.iter().map(|m| m.id.as_str()).collect();
    spec.manifests
        .iter()
        .enumerate()
        .map(|(i, m)| {
            Ok(manifest_expressions(m)
                .map_err(|r| r.within(&[Step::from("manifests"), Step::Index(i)]))?
                .iter()
                .flat_map(|f| roots(&f.expr))
                .filter(|r| ids.contains(r.as_str()))
                .collect())
        })
        .collect()
}

/// The order to apply the manifests in, as indexes: each after the ones it
/// reads, and otherwise in the order the template lists them.
pub fn order(spec: &ResourceTemplateSpec) -> Result<Vec<usize>, Rejection> {
    let reads = reads(spec)?;
    let mut done: Vec<bool> = vec![false; spec.manifests.len()];
    let mut out = Vec::new();
    while out.len() < spec.manifests.len() {
        let next = (0..spec.manifests.len()).find(|&i| {
            !done[i]
                && reads[i].iter().all(|id| {
                    spec.manifests
                        .iter()
                        .position(|m| &m.id == id)
                        .is_some_and(|j| j != i && done[j])
                })
        });
        let Some(i) = next else {
            let left: Vec<usize> = (0..spec.manifests.len()).filter(|&i| !done[i]).collect();
            let names: Vec<String> = left
                .iter()
                .map(|&i| format!("{:?}", spec.manifests[i].id))
                .collect();
            return Err(Rejection::new(
                reason::REFERENCE_CYCLE,
                format!(
                    "the manifests {} read each other in a cycle, so none can be applied first",
                    names.join(", ")
                ),
            )
            .at(at!["manifests", left.first().copied().unwrap_or_default()]));
        };
        done[i] = true;
        out.push(i);
    }
    Ok(out)
}

/// The one expression `text` is, written `${…}` with no text around it;
/// the message says what `place` is instead.
pub(crate) fn one_expression<'t>(text: &'t str, place: &str) -> Result<&'t str, String> {
    let exprs = expressions(text).map_err(|m| format!("{place}: {m}"))?;
    let [expr] = exprs.as_slice() else {
        return Err(format!("{place} must be one expression, written ${{…}}"));
    };
    if text.trim().len() != expr.len() + 3 {
        return Err(format!(
            "{place} must be one expression, written ${{…}}, with no text around it"
        ));
    }
    Ok(expr)
}

/// The expressions in a string, each the text between `${` and its closing
/// `}`. Braces inside the expression, in map literals and in quoted strings,
/// do not close it.
pub fn expressions(text: &str) -> Result<Vec<&str>, String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(start) = text[i..].find("${").map(|p| p + i) {
        let body = start + 2;
        let mut depth = 0usize;
        let mut quote: Option<u8> = None;
        let mut j = body;
        let end = loop {
            let Some(&b) = bytes.get(j) else {
                return Err(format!(
                    "the expression at offset {start} has no closing }}"
                ));
            };
            match quote {
                Some(_) if b == b'\\' => j += 1,
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None => match b {
                    b'\'' | b'"' => quote = Some(b),
                    b'{' => depth += 1,
                    b'}' if depth == 0 => break j,
                    b'}' => depth -= 1,
                    _ => {}
                },
            }
            j += 1;
        };
        let expr = &text[body..end];
        if expr.trim().is_empty() {
            return Err(format!("the expression at offset {start} is empty"));
        }
        out.push(expr);
        i = end + 1;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use appbahn_api::Manifest;

    fn template(
        parameters: Value,
        manifests: Value,
        ready_when: Option<&str>,
    ) -> ResourceTemplateSpec {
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
            parameters: Some(parameters),
            manifests: serde_json::from_value::<Vec<Manifest>>(manifests).expect("manifests"),
            ready_when: ready_when.map(str::to_owned),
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

    fn valid() -> ResourceTemplateSpec {
        template(
            json!({"type": "object", "properties": {
                "size": {"type": "string", "enum": ["small", "large"], "default": "small"},
                "replicas": {"type": "integer", "minimum": 1},
                "labels": {"type": "object", "additionalProperties": {"type": "string"}},
            }}),
            json!([
                {"id": "config", "template": {
                    "apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "${resource.metadata.name}"},
                    "data": {"size": "${params.size}", "note": "replicas: ${string(params.replicas)}"},
                }},
                {"id": "app", "template": {
                    "apiVersion": "apps/v1", "kind": "Deployment",
                    "metadata": {"name": "${resource.metadata.name}"},
                    "spec": {"replicas": "${params.replicas}", "template": {"metadata": {"annotations": {"config": "${config.metadata.name}"}}}},
                }},
            ]),
            Some("${app.status.readyReplicas == params.replicas}"),
        )
    }

    fn rejection(spec: &ResourceTemplateSpec) -> Rejection {
        check(spec).expect_err("the template should be rejected")
    }

    #[test]
    fn outputs_from_is_one_expression_giving_a_map_of_text() {
        let with = |text: &str| {
            let mut spec = valid();
            spec.outputs_from = Some(text.to_owned());
            spec
        };
        for good in [
            "${secret(config.metadata.name)}",
            "${ {'size': params.size, 'replicas': params.replicas} }",
        ] {
            check(&with(good)).unwrap_or_else(|r| panic!("{good}: {r}"));
        }
        for bad in [
            "keys: ${secret(config.metadata.name)}",
            "${secret('a')}${secret('b')}",
            "${params.size}",
            "${params.labels.size()}",
            "${ {'a': [params.size]} }",
            "${ {1: params.size} }",
            "${ {'a': randomString(8)} }",
        ] {
            let r = rejection(&with(bad));
            assert_eq!(r.reason, reason::INVALID_OUTPUT, "{bad}: {r}");
            assert_eq!(r.at, at![OUTPUTS_FROM], "{bad}: {r}");
            assert!(r.message.contains(OUTPUTS_FROM), "{bad}: {r}");
        }
        // Reading the same Secret in a ConfigMap is refused as ever.
        let mut leaking = with("${secret('creds')}");
        leaking.manifests[0].template["data"]["copy"] = json!("${secret('creds').token}");
        let r = rejection(&leaking);
        assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET, "{r}");
    }

    #[test]
    fn a_valid_template_passes() {
        let checked = check(&valid()).expect("accepted");
        assert!(checked.parameters["properties"]["size"].is_object());
    }

    #[test]
    fn a_template_without_parameters_passes_with_an_empty_object() {
        let mut spec = template(json!({}), json!([]), None);
        spec.parameters = None;
        assert_eq!(
            check(&spec).expect("accepted").parameters,
            json!({"type": "object"})
        );
    }

    #[test]
    fn a_reserved_parameter_name_is_rejected_by_name() {
        for name in RESERVED_FIELDS {
            let spec = template(
                json!({"type": "object", "properties": {name: {"type": "string"}}}),
                json!([]),
                None,
            );
            let r = rejection(&spec);
            assert_eq!(r.reason, reason::RESERVED_PARAMETER);
            assert!(r.message.contains(name), "{r}");
        }
    }

    #[test]
    fn an_invalid_schema_is_rejected_with_its_path() {
        let cases = [
            (json!({"type": "string"}), "must have type: object"),
            (
                json!({"type": "object", "properties": {"size": {"enum": ["a"]}}}),
                "parameters.properties.size has no type",
            ),
            (
                json!({"type": "object", "properties": {"size": {"type": "text"}}}),
                "unknown type",
            ),
            (
                json!({"type": "object", "properties": {"size": {"type": "string", "enumm": []}}}),
                "\"enumm\"",
            ),
            (
                json!({"type": "object", "properties": {"tags": {"type": "array"}}}),
                "array without items",
            ),
            (
                json!({"type": "object", "required": ["size"]}),
                "required names \"size\"",
            ),
            (
                json!({"type": "object", "properties": {"x": {"type": "object", "additionalProperties": true}}}),
                "must be a schema",
            ),
            (
                json!({"type": "object", "properties": {"x": {"type": "string", "oneOf": []}}}),
                "\"oneOf\"",
            ),
            (
                json!({"type": "object", "properties": {"x": {"type": "string", "x-kubernetes-validations": {"rule": "true"}}}}),
                "x-kubernetes-validations is not a list",
            ),
            (
                json!({"type": "object", "properties": {"x": {"type": "string", "x-kubernetes-validations": [{"message": "no rule"}]}}}),
                "has no rule",
            ),
            (
                json!({"type": "object", "properties": {"x": {"type": "string", "x-kubernetes-validations": [{"rule": "true", "severity": "warn"}]}}}),
                "\"severity\"",
            ),
        ];
        for (schema, expected) in cases {
            let r = rejection(&template(schema.clone(), json!([]), None));
            assert_eq!(r.reason, reason::INVALID_SCHEMA, "{schema}");
            assert!(r.message.contains(expected), "{schema}: {r}");
        }
    }

    #[test]
    fn untyped_nodes_are_allowed_where_a_crd_allows_them() {
        let spec = template(
            json!({"type": "object", "properties": {
                "port": {"x-kubernetes-int-or-string": true},
                "extra": {"type": "object", "x-kubernetes-preserve-unknown-fields": true},
            }}),
            json!([]),
            None,
        );
        assert!(check(&spec).is_ok());
    }

    #[test]
    fn validation_rules_and_map_lists_are_allowed_where_a_crd_allows_them() {
        let parameters = json!({"type": "object", "properties": {
            "storage": {
                "type": "string",
                "default": "10Gi",
                "x-kubernetes-validations": [{
                    "rule": "quantity(self).compareTo(quantity(oldSelf)) >= 0",
                    "message": "storage may only grow",
                    "reason": "FieldValueForbidden",
                }],
            },
            "tier": {
                "type": "string",
                "x-kubernetes-validations": [{
                    "rule": "!has(oldSelf) || self == oldSelf",
                    "optionalOldSelf": true,
                    "messageExpression": "'tier is fixed at ' + oldSelf.value()",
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
                        "fieldPath": ".partitions",
                    }],
                },
            },
        }, "x-kubernetes-validations": [{"rule": "self.tier != 'gold' || has(self.storage)"}]});
        let spec = template(parameters.clone(), json!([]), None);
        let checked = check(&spec).expect("accepted");
        let generated = crate::spec_schema(&checked.parameters, &spec);
        assert_eq!(
            generated["x-kubernetes-validations"],
            parameters["x-kubernetes-validations"]
        );
        for name in ["storage", "tier", "topics"] {
            assert_eq!(
                generated["properties"][name], parameters["properties"][name],
                "{name}"
            );
        }
    }

    #[test]
    fn an_expression_that_does_not_type_check_is_rejected_with_its_place() {
        let mut spec = valid();
        spec.manifests[0].template["data"]["size"] = json!("${params.size + 1}");
        let r = rejection(&spec);
        assert_eq!(r.reason, reason::INVALID_EXPRESSION);
        assert!(
            r.message.starts_with("manifest \"config\" at data.size:"),
            "{r}"
        );
    }

    #[test]
    fn a_missing_parameter_is_a_type_error() {
        let mut spec = valid();
        spec.manifests[0].template["data"]["size"] = json!("${params.colour}");
        let r = rejection(&spec);
        assert_eq!(r.reason, reason::INVALID_EXPRESSION);
        assert!(r.message.contains("colour"), "{r}");
    }

    #[test]
    fn a_reference_to_a_missing_manifest_is_rejected_by_name() {
        let mut spec = valid();
        spec.ready_when = Some("${db.status.ready}".into());
        let r = rejection(&spec);
        assert_eq!(r.reason, reason::UNKNOWN_MANIFEST);
        assert!(r.message.contains("\"db\""), "{r}");
    }

    #[test]
    fn ready_when_must_be_one_boolean_expression() {
        for (ready, expected) in [
            ("${params.size}", "not bool"),
            ("ready: ${true}", "no text around it"),
            ("true", "one expression"),
            ("${true", "no closing"),
        ] {
            let mut spec = valid();
            spec.ready_when = Some(ready.into());
            let r = rejection(&spec);
            assert_eq!(r.reason, reason::INVALID_EXPRESSION, "{ready}");
            assert!(r.message.contains(expected), "{ready}: {r}");
        }
    }

    #[test]
    fn manifests_need_distinct_usable_ids_and_a_kind() {
        for (manifests, expected) in [
            (
                json!([{"id": "a-b", "template": {"apiVersion": "v1", "kind": "ConfigMap"}}]),
                "not a name",
            ),
            (
                json!([{"id": "params", "template": {"apiVersion": "v1", "kind": "ConfigMap"}}]),
                "taken by a variable",
            ),
            (
                json!([
                    {"id": "a", "template": {"apiVersion": "v1", "kind": "ConfigMap"}},
                    {"id": "a", "template": {"apiVersion": "v1", "kind": "Secret"}},
                ]),
                "used twice",
            ),
            (
                json!([{"id": "a", "template": {"apiVersion": "v1"}}]),
                "no kind",
            ),
            (
                json!([{"id": "a", "template": {"apiVersion": "v1", "kind": "${params.kind}"}}]),
                "no kind",
            ),
        ] {
            let r = rejection(&template(json!({"type": "object"}), manifests, None));
            assert_eq!(r.reason, reason::INVALID_MANIFEST);
            assert!(r.message.contains(expected), "{r}");
        }
    }

    #[test]
    fn the_identity_is_checked() {
        for (field, value) in [
            ("group", "templates"),
            ("group", "appbahn.cloud"),
            ("group", "Templates.example.com"),
            ("kind", "store"),
            ("kind", "My-Store"),
            ("plural", "Stores"),
            ("version", "1"),
            ("version", "v1gamma1"),
            ("version", "v01"),
        ] {
            let mut spec = valid();
            match field {
                "group" => spec.crd.group = value.into(),
                "kind" => spec.crd.kind = value.into(),
                "plural" => spec.crd.plural = value.into(),
                _ => spec.crd.version = value.into(),
            }
            let r = rejection(&spec);
            assert_eq!(r.reason, reason::INVALID_CRD, "{field}={value}");
            assert!(r.message.contains(field), "{r}");
        }
        for version in ["v1", "v2beta3", "v10alpha1"] {
            assert!(is_version(version), "{version}");
        }
    }

    #[test]
    fn required_crds_name_a_kind_in_a_group_and_version_once() {
        let required = |api_version: &str, kind: &str| appbahn_api::RequiredCrd {
            api_version: api_version.into(),
            kind: kind.into(),
        };
        let mut spec = valid();
        spec.required_crds = vec![
            required("postgresql.cnpg.io/v1", "Cluster"),
            required("kafka.strimzi.io/v1beta2", "KafkaTopic"),
        ];
        assert!(check(&spec).is_ok());
        for (entry, field) in [
            (required("v1", "ConfigMap"), "apiVersion"),
            (required("apps/v1", "Deployment"), "apiVersion"),
            (required("postgresql.cnpg.io/1", "Cluster"), "apiVersion"),
            (required("postgresql.cnpg.io/v1", "cluster"), "kind"),
            (required("postgresql.cnpg.io/v1", "Cluster"), "kind"),
            (required("templates.appbahn.cloud/v1", "Store"), "kind"),
        ] {
            let mut spec = spec.clone();
            spec.required_crds.push(entry.clone());
            let r = rejection(&spec);
            assert_eq!(r.reason, reason::INVALID_REQUIREMENT, "{entry}");
            assert_eq!(show(&r.at), format!("requiredCRDs[2].{field}"), "{entry}");
        }
    }

    #[test]
    fn hints_are_checked_with_the_rest_of_the_template() {
        let mut spec = valid();
        let hints = |ui: Value| serde_json::from_value(ui).expect("hints");
        spec.ui = Some(hints(json!({
            "groups": [{"title": "Basics", "fields": ["size", "replicas"]}],
            "widgets": {"size": {"type": "radio"}, "replicas": {"type": "number"}},
        })));
        assert!(check(&spec).is_ok());
        for (ui, at) in [
            (
                json!({"widgets": {"sise": {"type": "radio"}}}),
                "ui.widgets.sise",
            ),
            (
                json!({"widgets": {"replicas": {"type": "toggle"}}}),
                "ui.widgets.replicas",
            ),
            (
                json!({"groups": [{"title": "Basics", "fields": ["color"]}]}),
                "ui.groups[0].fields[0]",
            ),
        ] {
            let mut spec = spec.clone();
            spec.ui = Some(hints(ui.clone()));
            let r = rejection(&spec);
            assert_eq!(r.reason, reason::INVALID_HINTS, "{ui}");
            assert_eq!(show(&r.at), at, "{ui}");
        }
    }

    #[test]
    fn observes_names_kinds_of_named_groups_and_never_secrets_core_kinds_or_rbac() {
        let mut spec = valid();
        spec.observes = vec![
            "core.strimzi.io/StrimziPodSet".into(),
            "apps/ControllerRevision".into(),
        ];
        assert!(check(&spec).is_ok());
        for entry in [
            // Secrets, in any form.
            "Secret",
            "/Secret",
            "v1/Secret",
            "core/Secret",
            "secrets",
            "example.com/Secret",
            // The core group.
            "Pod",
            "/ConfigMap",
            "v1/ConfigMap",
            "core/Pod",
            // RBAC.
            "rbac.authorization.k8s.io/ClusterRole",
            "rbac.authorization.k8s.io/RoleBinding",
            // Malformed.
            "",
            "core.strimzi.io/",
            "core.strimzi.io/v1/StrimziPodSet",
            "core.strimzi.io/strimziPodSet",
            "Core.Strimzi.io/StrimziPodSet",
            "core strimzi/StrimziPodSet",
            // Twice.
            "core.strimzi.io/StrimziPodSet",
        ] {
            let mut spec = spec.clone();
            spec.observes.push(entry.into());
            let r = rejection(&spec);
            assert_eq!(r.reason, reason::INVALID_OBSERVES, "{entry:?}");
            assert_eq!(show(&r.at), "observes[2]", "{entry:?}");
        }
    }

    #[test]
    fn expressions_are_found_with_nested_braces_and_quotes() {
        assert_eq!(
            expressions("a ${ {'k': '}'}['k'] } b ${x}").expect("parsed"),
            vec![" {'k': '}'}['k'] ", "x"]
        );
        assert_eq!(
            expressions("no expressions").expect("parsed"),
            Vec::<&str>::new()
        );
        assert!(expressions("${}").is_err());
        assert!(expressions("${'}").is_err());
    }

    #[test]
    fn a_function_outside_the_language_is_rejected_by_name() {
        for (expr, name) in [
            ("${env('HOME')}", "env"),
            ("${http.get('https://example.com')}", "http"),
            ("${params.size.exec()}", "exec"),
        ] {
            let mut spec = valid();
            spec.manifests[0].template["data"]["size"] = json!(expr);
            let r = rejection(&spec);
            assert!(
                [
                    reason::UNKNOWN_FUNCTION,
                    reason::INVALID_EXPRESSION,
                    reason::UNKNOWN_MANIFEST
                ]
                .contains(&r.reason),
                "{expr}: {r}"
            );
            assert!(r.message.contains(name), "{expr}: {r}");
        }
        let mut spec = valid();
        spec.manifests[0].template["data"]["size"] = json!("${env('HOME')}");
        assert_eq!(rejection(&spec).reason, reason::UNKNOWN_FUNCTION);
    }

    #[test]
    fn a_random_value_fills_only_a_field_that_can_be_kept() {
        let mut spec = valid();
        spec.manifests[0].template["data"]["token"] = json!("t-${randomString(16)}");
        assert!(check(&spec).is_ok(), "{:?}", check(&spec));

        let mut spec = valid();
        spec.ready_when = Some("${randomString(4) == 'abcd'}".into());
        let r = rejection(&spec);
        assert_eq!(r.reason, reason::INVALID_EXPRESSION);
        assert_eq!(r.at, at!["readyWhen"]);
        assert!(
            r.message.contains("readyWhen calls randomString()")
                && r.message.contains("kept on every later render")
                && r.message.contains("the same value on every render"),
            "{r}"
        );

        let mut spec = valid();
        spec.manifests[1].template["spec"]["template"]["spec"] = json!({"containers": [
            {"name": "app", "env": [{"name": "TOKEN", "value": "${randomString(8)}"}]},
        ]});
        let r = rejection(&spec);
        assert_eq!(r.reason, reason::INVALID_EXPRESSION);
        assert_eq!(
            show(&r.at),
            "manifests[1].template.spec.template.spec.containers[0].env[0].value"
        );
        assert!(
            r.message.contains("an item of a list cannot be kept"),
            "{r}"
        );

        let mut spec = valid();
        spec.provides = vec!["store/v1".into()];
        spec.outputs
            .insert("token".into(), "${randomString(8)}".into());
        let r = rejection(&spec);
        assert_eq!(r.reason, reason::INVALID_OUTPUT);
        assert_eq!(r.at, at!["outputs", "token"]);
        assert!(
            r.message
                .contains("reads a generated value from its Secret with secret()"),
            "{r}"
        );
    }

    #[test]
    fn a_for_each_its_key_or_a_whole_string_data_take_no_random_value() {
        for (list, key, field) in [
            ("${[randomString(2)]}", "${each}", "forEach"),
            ("${['a', 'b']}", "${each}-${randomString(2)}", "key"),
        ] {
            let mut spec = valid();
            spec.manifests[0].for_each = Some(list.into());
            spec.manifests[0].key = Some(key.into());
            let r = rejection(&spec);
            assert_eq!(r.reason, reason::INVALID_FOR_EACH, "{field}");
            assert_eq!(r.at, at!["manifests", 0, field]);
            assert!(
                r.message.contains(&format!("{field} calls randomString()")),
                "{r}"
            );
        }
        let mut spec = valid();
        spec.manifests[0].template = json!({
            "apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": "${resource.metadata.name}"},
            "stringData": "${{'password': randomString(8)}}",
        });
        let r = rejection(&spec);
        assert_eq!(r.reason, reason::INVALID_EXPRESSION);
        assert!(r.message.contains("its own field"), "{r}");
    }

    #[test]
    fn manifests_that_read_each_other_in_a_cycle_are_rejected() {
        let mut spec = valid();
        spec.manifests[0].template["data"]["app"] = json!("${app.metadata.name}");
        let r = rejection(&spec);
        assert_eq!(r.reason, reason::REFERENCE_CYCLE);
        assert!(r.message.contains("\"config\", \"app\""), "{r}");

        let mut spec = valid();
        spec.manifests[0].template["data"]["self"] = json!("${config.metadata.name}");
        assert_eq!(rejection(&spec).reason, reason::REFERENCE_CYCLE);
    }

    #[test]
    fn a_macro_variable_named_like_a_manifest_reads_no_manifest() {
        let mut spec = valid();
        spec.manifests[0].template["data"]["names"] =
            json!("${[resource.metadata.name].map(config, config + '-a')[0]}");
        spec.manifests[0].template["data"]["apps"] =
            json!("${[resource.metadata.name].map(app, app)[0]}");
        assert!(check(&spec).is_ok(), "{:?}", check(&spec).err());
        assert_eq!(order(&spec).expect("an order"), [0, 1]);
        assert!(reads(&spec).expect("reads")[0].is_empty());
    }

    #[test]
    fn manifests_are_applied_after_the_ones_they_read() {
        let mut spec = valid();
        spec.manifests.reverse();
        assert_eq!(order(&spec).expect("an order"), [1, 0]);
        assert_eq!(order(&valid()).expect("an order"), [0, 1]);
    }

    #[test]
    fn a_rejection_says_where_in_the_template_its_fault_is() {
        let path = |spec: &ResourceTemplateSpec| crate::path::show(&rejection(spec).at);
        let mut spec = valid();
        spec.crd.version = "one".into();
        assert_eq!(path(&spec), "crd.version");
        let mut spec = valid();
        spec.parameters.as_mut().expect("parameters")["properties"]["size"]["type"] = json!("text");
        assert_eq!(path(&spec), "parameters.properties.size.type");
        let mut spec = valid();
        spec.manifests[1].template["metadata"]["annotations"] =
            json!({"example.com/x": "${params.missing}"});
        assert_eq!(
            path(&spec),
            "manifests[1].template.metadata.annotations['example.com/x']"
        );
        let mut spec = valid();
        spec.ready_when = Some("${params.size}".into());
        assert_eq!(path(&spec), "readyWhen");
        let spec = with_topics(topic(Some("${params.topics}"), None, "x"));
        assert_eq!(path(&spec), "manifests[2].forEach");
        let mut spec = valid();
        spec.manifests[0].template["data"]["size"] = json!("${app.metadata.name}");
        assert_eq!(
            path(&spec),
            "manifests[0]",
            "a cycle is at its first manifest"
        );
    }

    #[test]
    fn yields_must_be_field_paths() {
        let mut spec = valid();
        spec.manifests[1].yields =
            vec!["spec.replicas".into(), "metadata.annotations['a/b']".into()];
        assert!(check(&spec).is_ok());
        spec.manifests[1].yields = vec!["spec[replicas]".into()];
        let r = rejection(&spec);
        assert_eq!(r.reason, reason::INVALID_MANIFEST);
        assert!(r.message.contains("\"app\" yields"), "{r}");
    }

    #[test]
    fn roots_are_the_names_an_expression_starts_from() {
        fn names(e: &str) -> Vec<String> {
            roots(e).into_iter().collect()
        }
        assert_eq!(names("db.status.ready == params.db"), ["db", "params"]);
        assert_eq!(names("'cm.x' + \"db\" + r'app' + x"), ["x"]);
        assert_eq!(names("size(cm.data) > 1.5e3"), ["cm"]);
        assert_eq!(names("params.names.map(config, config)"), ["params"]);
        // An expression that does not parse falls back to every name in it.
        assert_eq!(names("db.x +"), ["db"]);
        assert_eq!(names("'''a ' b''' + c"), ["c"]);
    }

    fn with_topics(topics: Value) -> ResourceTemplateSpec {
        let mut spec = valid();
        let mut params = spec.parameters.take().expect("parameters");
        params["properties"]["topics"] = json!({"type": "array", "items": {
            "type": "object", "properties": {"name": {"type": "string"}},
        }});
        spec.parameters = Some(params);
        let mut manifests = serde_json::to_value(&spec.manifests).expect("manifests");
        manifests.as_array_mut().expect("a list").push(topics);
        spec.manifests = serde_json::from_value(manifests).expect("manifests");
        spec
    }

    fn topic(for_each: Option<&str>, key: Option<&str>, name: &str) -> Value {
        let mut manifest = json!({"id": "topics", "template": {
            "apiVersion": "v1", "kind": "ConfigMap",
            "metadata": {"name": name},
        }});
        if let Some(f) = for_each {
            manifest["forEach"] = json!(f);
        }
        if let Some(k) = key {
            manifest["key"] = json!(k);
        }
        manifest
    }

    #[test]
    fn a_for_each_over_a_parameter_list_with_a_key_passes() {
        let spec = with_topics(topic(
            Some("${params.topics}"),
            Some("${each.name}"),
            "${resource.metadata.name}-${each.name}",
        ));
        assert!(check(&spec).is_ok(), "{:?}", check(&spec));
        let spec = with_topics(topic(
            Some("${resource.spec.topics.filter(t, t.name != 'x')}"),
            Some("topic-${each.name}"),
            "${each.name}-${config.metadata.name}",
        ));
        assert!(check(&spec).is_ok(), "{:?}", check(&spec));
    }

    #[test]
    fn a_for_each_over_another_objects_status_is_rejected() {
        for (for_each, expected) in [
            ("${config.status.topics}", "reads \"config\""),
            ("${app.status.conditions}", "reads \"app\""),
            ("${resource.status.conditions}", "status"),
        ] {
            let spec = with_topics(topic(Some(for_each), Some("${each.name}"), "${each.name}"));
            let r = rejection(&spec);
            assert_eq!(r.reason, reason::INVALID_FOR_EACH, "{for_each}: {r}");
            assert!(r.message.contains(expected), "{for_each}: {r}");
        }
    }

    #[test]
    fn for_each_and_key_are_checked() {
        for (for_each, key, name, expected) in [
            (Some("${params.topics}"), None, "${each.name}", "no key"),
            (None, Some("${each.name}"), "x", "a key but no forEach"),
            (Some("${params.size}"), Some("${each}"), "x", "not a list"),
            (
                Some("items: ${params.topics}"),
                Some("${each.name}"),
                "x",
                "no text around it",
            ),
            (
                Some("${params.topics}"),
                Some("topic"),
                "x",
                "has no expression",
            ),
            (
                Some("${params.topics}"),
                Some("${params.size}"),
                "x",
                "does not read each",
            ),
            (
                Some("${params.topics}"),
                Some("${each.name}-${app.metadata.name}"),
                "x",
                "reads \"app\"",
            ),
            (
                Some("${params.topics}"),
                Some("${size(each.name)}"),
                "x",
                "not string",
            ),
            (
                Some("${params.topics}"),
                Some("${each.colour}"),
                "x",
                "colour",
            ),
            (None, None, "${each.name}", "only a manifest with forEach"),
        ] {
            let spec = with_topics(topic(for_each, key, name));
            let r = rejection(&spec);
            assert_eq!(
                r.reason,
                reason::INVALID_FOR_EACH,
                "{for_each:?} {key:?}: {r}"
            );
            assert!(r.message.contains(expected), "{for_each:?} {key:?}: {r}");
        }
    }

    #[test]
    fn other_manifests_read_for_each_objects_by_key() {
        let mut spec = with_topics(topic(
            Some("${params.topics}"),
            Some("${each.name}"),
            "${each.name}",
        ));
        spec.manifests[0].template["data"]["orders"] = json!("${topics['orders'].metadata.uid}");
        assert!(check(&spec).is_ok(), "{:?}", check(&spec));
        spec.manifests[0].template["data"]["orders"] = json!("${topics[0].metadata.uid}");
        assert_eq!(rejection(&spec).reason, reason::INVALID_EXPRESSION);
    }

    #[test]
    fn a_template_condition_has_a_type_of_its_own_and_gives_text() {
        let mut spec = template(json!({"type": "object"}), json!([]), None);
        spec.conditions = BTreeMap::from([(
            "DomainNotVerified".to_owned(),
            "${resource.metadata.name}".to_owned(),
        )]);
        assert!(check(&spec).is_ok());
        for (type_, expr, says) in [
            ("domainNotVerified", "${''}", "is not a condition type"),
            ("Ready", "${''}", "the controller reports itself"),
            ("Late", "${1}", "not string"),
            ("Late", "late: ${''}", "no text around it"),
            ("Late", "${randomString(4)}", "calls randomString()"),
        ] {
            spec.conditions = BTreeMap::from([(type_.to_owned(), expr.to_owned())]);
            let r = check(&spec).expect_err(expr);
            assert_eq!(r.reason, reason::INVALID_CONDITION, "{r}");
            assert!(r.message.contains(says), "{r}");
        }
    }

    #[test]
    fn a_condition_that_reads_a_secret_value_is_refused_naming_its_source() {
        let mut spec = template(
            json!({"type": "object"}),
            json!([
                {"id": "pw", "template": {
                    "apiVersion": "v1", "kind": "Secret", "metadata": {"name": "p"},
                    "stringData": {"password": "x"},
                }},
                {"id": "db", "inlineSecrets": ["spec.auth.password"], "template": {
                    "apiVersion": "db.example.com/v1", "kind": "Database", "metadata": {"name": "d"},
                    "spec": {"auth": {"password": "${pw.data.password}"}, "host": "db"},
                }},
                {"id": "config", "template": {
                    "apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": "c"},
                    "data": {"host": "db"},
                }},
            ]),
            None,
        );
        for (expr, source) in [
            ("${secret('x').y}", "secret()"),
            ("${pw.data.password}", "the Secret of manifest \"pw\""),
            ("${string(pw)}", "the Secret of manifest \"pw\""),
            ("${[pw][0].data.password}", "the Secret of manifest \"pw\""),
            (
                "${db.spec.auth.password}",
                "manifest \"db\" at spec.auth.password",
            ),
            (
                "${string(db.spec)}",
                "manifest \"db\" at spec.auth.password",
            ),
            ("${expand({'a': 'b'}).a}", "expand()"),
        ] {
            spec.conditions = BTreeMap::from([("Late".to_owned(), expr.to_owned())]);
            let r = check(&spec).expect_err(expr);
            assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET, "{expr}: {r}");
            assert!(
                r.message.starts_with(&format!(
                    "condition \"Late\" reads a secret value, read from {source}"
                )),
                "{expr}: {r}"
            );
            assert!(r.message.contains("shown in the instance's status"), "{r}");
            assert_eq!(r.at, at!["conditions", "Late"], "{expr}");
        }
        for expr in [
            "${config.data.host}",
            "${db.spec.host}",
            "${pw.metadata.name}",
        ] {
            spec.conditions = BTreeMap::from([("Late".to_owned(), expr.to_owned())]);
            assert!(check(&spec).is_ok(), "{expr}: {:?}", check(&spec));
        }
    }

    #[test]
    fn outputs_need_no_contract() {
        let mut spec = template(json!({"type": "object"}), json!([]), None);
        spec.outputs = BTreeMap::from([(
            "url".to_owned(),
            "https://${resource.metadata.name}.apps.example.com".to_owned(),
        )]);
        assert!(check(&spec).is_ok());
    }
}
