//! The check a template passes before its CRD is generated or updated: the
//! kind's identity and the CRDs it requires are well formed, the parameter
//! schema is a structural schema with no reserved names, every manifest has
//! an id and well-formed yields, every expression type-checks against the parameters and the
//! manifests and calls only functions of the template language, a manifest
//! with `forEach` lists items from the instance's own spec and gives each a
//! key, no manifests read each other in a cycle, the outputs are well formed,
//! and no secret value lands outside a Secret. Whether the template has the
//! outputs its contracts require is checked with the contracts, by
//! [`crate::secrets::check_provides`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use appbahn_api::{
    ContractRef, CrdIdentity, GROUP, Manifest, RESERVED_FIELDS, ResourceTemplateSpec, is_dns_label,
    is_version,
};
use appbahn_cel::{Env, Program, Type};
use serde_json::{Value, json};

use crate::path::{FieldPath, Step, at, show, strings};
use crate::secrets::{self, SECRET_FUNCTION};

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
    /// An output's key cannot be a Secret's key, or the template has
    /// outputs but provides no contract.
    pub const INVALID_OUTPUT: &str = "InvalidOutput";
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
}

/// The names expressions always see; no manifest may take them.
const VARIABLES: [&str; 3] = ["params", "resource", "each"];

/// The keywords a parameter schema may use: the OpenAPI v3 subset of a CRD's
/// structural schema.
const KEYWORDS: [&str; 30] = [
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
    let parameters = spec
        .parameters
        .clone()
        .unwrap_or_else(|| json!({"type": "object"}));
    check_schema(&[Step::from("parameters")], &parameters, true)?;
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
    check_expressions(spec, &parameters)?;
    check_outputs(spec, &parameters)?;
    order(spec)?;
    secrets::check(spec)?;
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

/// Type-checks every expression in the manifests and in `readyWhen`.
fn check_expressions(spec: &ResourceTemplateSpec, parameters: &Value) -> Result<(), Rejection> {
    let vars = environment(parameters, &spec.manifests)?;
    let env = &vars.env;
    for (i, manifest) in spec.manifests.iter().enumerate() {
        let within = at!["manifests", i];
        let items = for_each(&vars, manifest).map_err(|r| r.within(&within))?;
        let env = items.as_ref().map_or(env, |i| &i.env);
        for found in manifest_expressions(manifest).map_err(|r| r.within(&within))? {
            compile(env, &found.place, &found.expr)
                .map_err(|r| r.at(found.at.clone()).within(&within))?;
        }
    }
    if let Some(ready) = &spec.ready_when {
        let invalid =
            |m: String| Rejection::new(reason::INVALID_EXPRESSION, m).at(at!["readyWhen"]);
        let exprs = expressions(ready).map_err(|m| invalid(format!("readyWhen: {m}")))?;
        let whole = ready.trim();
        let [expr] = exprs.as_slice() else {
            return Err(invalid(
                "readyWhen must be one expression, written ${…}".to_owned(),
            ));
        };
        if whole.len() != expr.len() + 3 {
            return Err(invalid(
                "readyWhen must be one expression, written ${…}, with no text around it".to_owned(),
            ));
        }
        if is_call(expr, SECRET_FUNCTION) {
            return Err(invalid(
                "readyWhen reads secret(); only manifests and outputs may read Secrets".to_owned(),
            ));
        }
        let ty = compile(env, "readyWhen", expr).map_err(|r| r.at(at!["readyWhen"]))?;
        if !matches!(ty, Type::Bool | Type::Dyn) {
            return Err(invalid(format!("readyWhen is of type {ty}, not bool")));
        }
    }
    Ok(())
}

/// Checks the contracts the template names and its outputs: each
/// `provides` entry is `<name>/<version>` and no two share a name, since
/// their binding Secrets would; outputs need a contract to be written for;
/// each output's key can be a Secret's key, other than `type`, which holds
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
    if spec.provides.is_empty() && !spec.outputs.is_empty() {
        return Err(Rejection::new(
            reason::INVALID_OUTPUT,
            "the template has outputs but provides no contract; outputs are written to the binding Secret of each contract it provides",
        )
        .at(at!["outputs"]));
    }
    let vars = environment(parameters, &spec.manifests)?;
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
    Ok(())
}

/// The types of the variables expressions see: the instance's parameters
/// as `params`, the instance itself as `resource`, and each manifest by its
/// id: its object, or for a manifest with `forEach` a map from each key to
/// its object.
pub(crate) struct Variables {
    pub params: Type,
    pub resource: Type,
    /// Every variable of `env`.
    vars: Vec<(String, Type)>,
    pub env: Env,
    /// What `forEach` and `key` see: `params`, and `resource` without its
    /// status.
    spec_only: Vec<(String, Type)>,
    /// The manifest ids.
    ids: BTreeSet<String>,
}

/// The variables expressions see, for these parameters and manifests.
pub(crate) fn environment(
    parameters: &Value,
    manifests: &[Manifest],
) -> Result<Variables, Rejection> {
    let spec = crate::spec_schema(parameters);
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
    let spec_only = vec![
        ("params".to_owned(), params.clone()),
        (
            "resource".to_owned(),
            Type::from_resource_schema("resource", &own),
        ),
    ];
    let mut vars = vec![
        ("params".to_owned(), params.clone()),
        ("resource".to_owned(), resource.clone()),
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
        .map_err(schema)?;
    Ok(Variables {
        params,
        resource,
        vars,
        env,
        spec_only,
        ids: manifests.iter().map(|m| m.id.clone()).collect(),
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
    let exprs = expressions(list).map_err(|m| invalid("forEach", format!("forEach: {m}")))?;
    let [expr] = exprs.as_slice() else {
        return Err(invalid(
            "forEach",
            "forEach must be one expression, written ${…}".to_owned(),
        ));
    };
    if list.trim().len() != expr.len() + 3 {
        return Err(invalid(
            "forEach",
            "forEach must be one expression, written ${…}, with no text around it".to_owned(),
        ));
    }
    let own_spec = |place: &str, expr: &str| -> Result<(), Rejection> {
        if is_call(expr, SECRET_FUNCTION) {
            return Err(invalid(
                place,
                format!("{place} reads secret(): items come from the instance's own spec"),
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
                i = secrets::skip_quoted(bytes, i);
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
}
