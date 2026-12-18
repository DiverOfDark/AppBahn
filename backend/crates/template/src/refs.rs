//! References: a string parameter whose schema has `x-appbahn-ref:
//! <contract>` names a resource of that contract in the instance's own
//! namespace, by its name. The parameter may sit in objects, lists and
//! maps, as `mounts[*].volume` does in a list of mounts.
//!
//! The controller resolves each name the instance gives as it resolves what
//! fills a slot: to the one resource of that name whose template provides
//! the contract. Expressions read what it gives as
//! `refs['<contract>'][<name>]`, the same as what fills a slot: its
//! `outputs` by key and the name of its `bindingSecret`. `refs` has an
//! entry for every contract a parameter references, a map from each name
//! the instance gives to what it gives, empty when it gives none.
//!
//! A renderer gets `refs` inside the value of `deps`, under the key
//! [`KEY`], which no slot can have.

use std::collections::{BTreeMap, BTreeSet};

use appbahn_api::{ContractRef, is_dns_label};
use appbahn_cel::Type;
use serde_json::{Map, Value, json};

use crate::secrets::Read;
use crate::slots::Filled;

/// The variable expressions read the references from.
pub const REFS: &str = "refs";

/// The schema keyword that makes a string parameter a reference, with the
/// contract as its value.
pub const EXTENSION: &str = "x-appbahn-ref";

/// The key of the value of `deps` a renderer reads `refs` from: no slot
/// has a name that starts with `@`.
pub const KEY: &str = "@refs";

/// A step from a schema to the schema of a value in it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    /// The property of this name.
    Field(String),
    /// Any item of a list.
    Items,
    /// Any value of a map.
    Values,
}

/// A reference parameter of a schema: where it is and its contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    steps: Vec<Step>,
    /// The contract, such as `volume/v1`.
    pub contract: String,
}

impl Declared {
    /// Where it is, such as `mounts[*].volume`.
    pub fn path(&self) -> String {
        show(self.steps.iter().map(|s| match s {
            Step::Field(name) => Some(name.as_str()),
            Step::Items | Step::Values => None,
        }))
    }

    /// Where it is in the parameter schema, such as
    /// `["properties", "mounts", "items", "properties", "volume"]`.
    pub fn schema_path(&self) -> Vec<&str> {
        self.steps
            .iter()
            .flat_map(|s| match s {
                Step::Field(name) => vec!["properties", name.as_str()],
                Step::Items => vec!["items"],
                Step::Values => vec!["additionalProperties"],
            })
            .collect()
    }
}

/// A path of fields and items, such as `mounts[0].volume`, with `[*]` for
/// any item.
fn show<'a>(steps: impl Iterator<Item = Option<&'a str>>) -> String {
    let mut out = String::new();
    for step in steps {
        match step {
            Some(name) if out.is_empty() => out.push_str(name),
            Some(name) => {
                out.push('.');
                out.push_str(name);
            }
            None => out.push_str("[*]"),
        }
    }
    out
}

/// The reference parameters of a parameter schema, in the order of their
/// paths.
pub fn declared(parameters: &Value) -> Vec<Declared> {
    let mut out = Vec::new();
    walk(parameters, &mut Vec::new(), &mut out);
    out
}

fn walk(schema: &Value, steps: &mut Vec<Step>, out: &mut Vec<Declared>) {
    if let Some(contract) = schema.get(EXTENSION).and_then(Value::as_str) {
        out.push(Declared {
            steps: steps.clone(),
            contract: contract.to_owned(),
        });
    }
    if let Some(Value::Object(props)) = schema.get("properties") {
        for (name, prop) in props {
            steps.push(Step::Field(name.clone()));
            walk(prop, steps, out);
            steps.pop();
        }
    }
    for (key, step) in [
        ("items", Step::Items),
        ("additionalProperties", Step::Values),
    ] {
        if let Some(inner @ Value::Object(_)) = schema.get(key) {
            steps.push(step);
            walk(inner, steps, out);
            steps.pop();
        }
    }
}

/// The contracts the reference parameters of a parameter schema name.
pub fn contracts(parameters: &Value) -> BTreeSet<String> {
    declared(parameters)
        .into_iter()
        .map(|d| d.contract)
        .collect()
}

/// A reference an instance makes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reference {
    /// The contract, such as `volume/v1`.
    pub contract: String,
    /// The name of the resource it names.
    pub name: String,
    /// The first parameter that names it, as the instance has it, such as
    /// `mounts[0].volume`.
    pub parameter: String,
}

impl Reference {
    /// The parameter, for messages: `parameter mounts[0].volume`.
    pub fn place(&self) -> String {
        format!("parameter {}", self.parameter)
    }
}

/// The references an instance's spec makes with the parameters of this
/// schema: each contract and name once, with the first parameter that
/// names it, in the order of contract and name. A value that is not a
/// resource's name, a lowercase DNS label, names nothing and is left out.
pub fn references(parameters: &Value, spec: &Value) -> Vec<Reference> {
    let mut found: BTreeMap<(String, String), String> = BTreeMap::new();
    for declared in declared(parameters) {
        let mut values = Vec::new();
        collect(spec, &declared.steps, &mut Vec::new(), &mut values);
        for (at, value) in values {
            let Some(name) = value.as_str().filter(|n| is_dns_label(n)) else {
                continue;
            };
            found
                .entry((declared.contract.clone(), name.to_owned()))
                .or_insert(at);
        }
    }
    found
        .into_iter()
        .map(|((contract, name), parameter)| Reference {
            contract,
            name,
            parameter,
        })
        .collect()
}

/// The values at `steps` in `value`, each with its path.
fn collect<'a>(
    value: &'a Value,
    steps: &[Step],
    at: &mut Vec<String>,
    out: &mut Vec<(String, &'a Value)>,
) {
    let Some((step, rest)) = steps.split_first() else {
        let mut path = String::new();
        for part in at.iter() {
            if !path.is_empty() && !part.starts_with('[') {
                path.push('.');
            }
            path.push_str(part);
        }
        out.push((path, value));
        return;
    };
    match (step, value) {
        (Step::Field(name), Value::Object(map)) => {
            if let Some(inner) = map.get(name) {
                at.push(name.clone());
                collect(inner, rest, at, out);
                at.pop();
            }
        }
        (Step::Items, Value::Array(items)) => {
            for (i, item) in items.iter().enumerate() {
                at.push(format!("[{i}]"));
                collect(item, rest, at, out);
                at.pop();
            }
        }
        (Step::Values, Value::Object(map)) => {
            for (key, inner) in map {
                at.push(format!("[{key:?}]"));
                collect(inner, rest, at, out);
                at.pop();
            }
        }
        _ => {}
    }
}

/// The value of `refs` for an instance whose parameter schema references
/// `contracts`: for each contract, a map from each name to what the
/// resource of that name gives, as [`crate::slots::value`] gives what
/// fills a slot.
pub fn value(contracts: &BTreeSet<String>, filled: &[(Reference, Filled)]) -> Value {
    let mut refs: Map<String, Value> = contracts.iter().map(|c| (c.clone(), json!({}))).collect();
    for (reference, given) in filled {
        if let Some(Value::Object(names)) = refs.get_mut(&reference.contract) {
            names.insert(reference.name.clone(), given.value());
        }
    }
    Value::Object(refs)
}

/// `deps` with `refs` in it, as a renderer takes them.
pub fn with_refs(mut deps: Value, refs: Value) -> Value {
    if !deps.is_object() {
        deps = json!({});
    }
    deps[KEY] = refs;
    deps
}

/// `deps` without `refs`, and `refs`, from the value a renderer takes.
pub(crate) fn split(deps: &Value) -> (Value, Value) {
    let mut deps = match deps {
        Value::Object(_) => deps.clone(),
        _ => json!({}),
    };
    let refs = deps
        .as_object_mut()
        .and_then(|d| d.remove(KEY))
        .unwrap_or_else(|| json!({}));
    (deps, refs)
}

/// The type of `refs`: a map from each contract to a map from each name to
/// what the resource gives, its `outputs`, a map from key to text, and its
/// `bindingSecret`.
pub(crate) fn refs_type() -> Type {
    Type::Map(
        Box::new(Type::String),
        Box::new(Type::Map(
            Box::new(Type::String),
            Box::new(Filled::object_type(format!("{REFS}.@resource"))),
        )),
    )
}

/// The outputs of the referenced resources a read of `refs` may reach,
/// each as its contract and the key it reads, or `None` for all of them:
/// `refs['volume/v1'][m.volume].outputs.claimName` reaches `volume/v1`'s
/// `claimName`. A contract the expression computes may be any of
/// `contracts`. A read that stops above the outputs reaches all of them,
/// unless the expression only counts it, tests it or goes over its keys.
pub(crate) fn reached(contracts: &BTreeSet<String>, read: &Read) -> Vec<(String, Option<String>)> {
    if read.root != REFS {
        return Vec::new();
    }
    let Some(key) = crate::slots::below(read, read.path.get(2..).unwrap_or_default()) else {
        return Vec::new();
    };
    contracts
        .iter()
        .filter(|c| {
            read.path
                .first()
                .is_none_or(|first| crate::slots::is(first, c))
        })
        .map(|c| (c.clone(), key.clone()))
        .collect()
}

/// Checks the reference parameters of a parameter schema at `here`: the
/// value of `x-appbahn-ref` is a contract, on a schema of type string.
pub(crate) fn check_node(node: &Map<String, Value>, here: &str) -> Result<(), String> {
    let Some(value) = node.get(EXTENSION) else {
        return Ok(());
    };
    let Some(text) = value.as_str() else {
        return Err(format!(
            "{here}.{EXTENSION} is not a contract such as volume/v1"
        ));
    };
    ContractRef::parse(text).map_err(|m| format!("{here}.{EXTENSION}: {m}"))?;
    if node.get("type").and_then(Value::as_str) != Some("string") {
        return Err(format!(
            "{here} has {EXTENSION}, but a reference is the name of a resource: a parameter of type string"
        ));
    }
    Ok(())
}

/// A schema without its `x-appbahn-ref` keywords, which a CRD's schema
/// does not allow.
pub fn strip(schema: &mut Value) {
    let Value::Object(map) = schema else {
        return;
    };
    map.remove(EXTENSION);
    if let Some(Value::Object(props)) = map.get_mut("properties") {
        props.values_mut().for_each(strip);
    }
    for key in ["items", "additionalProperties"] {
        if let Some(inner) = map.get_mut(key) {
            strip(inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::reason;
    use crate::secrets::reads_past_keys;
    use crate::{Renderer, check, check_contracts, spec_schema};
    use appbahn_api::{ContractSpec, ResourceTemplateSpec};
    use std::sync::LazyLock;

    static TOY: LazyLock<ContractSpec> = LazyLock::new(|| {
        serde_json::from_value(json!({"keys": [
            {"name": "host"},
            {"name": "password", "secret": true},
        ]}))
        .expect("a contract")
    });

    fn toy(name: &str) -> Option<&'static ContractSpec> {
        (name == "toy-v1").then_some(&*TOY)
    }

    /// A template whose list parameter `uses` names resources of `toy/v1`
    /// in `uses[*].toy`, with a ConfigMap and a Secret of these data.
    fn template(config: Value, secret: Value) -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Shop", "plural": "shops", "version": "v1"},
            "templateVersion": "1.0.0",
            "parameters": {"type": "object", "properties": {"uses": {
                "type": "array",
                "items": {"type": "object", "properties": {
                    "toy": {"type": "string", "x-appbahn-ref": "toy/v1"},
                }},
            }}},
            "manifests": [
                {"id": "config", "template": {
                    "apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "${resource.metadata.name}"},
                    "data": config,
                }},
                {"id": "creds", "template": {
                    "apiVersion": "v1", "kind": "Secret",
                    "metadata": {"name": "${resource.metadata.name}-creds"},
                    "stringData": secret,
                }},
            ],
        }))
        .expect("a template")
    }

    #[test]
    fn a_reference_parameter_reads_the_outputs_of_the_resource_it_names_as_refs() {
        let spec = template(
            json!({
                "hosts": "${params.uses.map(u, refs['toy/v1'][u.toy].outputs.host).join(',')}",
                "count": "${string(size(refs['toy/v1']))}",
            }),
            json!({"password": "${refs['toy/v1']['orders'].outputs.password}"}),
        );
        let checked = check(&spec).expect("accepted");
        check_contracts(&spec, toy).expect("its contract defines what it reads");
        // The generated kind's schema has no x-appbahn-ref.
        let crd = spec_schema(&checked.parameters, &spec);
        assert!(!crd.to_string().contains(EXTENSION), "{crd}");

        let instance = json!({
            "metadata": {"name": "shop", "namespace": "prod"},
            "spec": {"uses": [{"toy": "orders"}, {"toy": "audit"}]},
        });
        let found = references(
            spec.parameters.as_ref().expect("parameters"),
            &instance["spec"],
        );
        let filled: Vec<_> = found
            .into_iter()
            .map(|r| {
                let given = Filled {
                    outputs: Some(BTreeMap::from([
                        ("host".to_owned(), format!("{}-host", r.name)),
                        ("password".to_owned(), "pw".to_owned()),
                    ])),
                    binding_secret: format!("{}-toy-binding", r.name),
                };
                (r, given)
            })
            .collect();
        let refs = value(&BTreeSet::from(["toy/v1".to_owned()]), &filled);
        let deps = with_refs(json!({}), refs);
        let plan =
            Renderer::new(&spec)
                .expect("a renderer")
                .render(&instance, &deps, &BTreeMap::new());
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        assert_eq!(
            plan.objects[0].object["data"],
            json!({"hosts": "orders-host,audit-host", "count": "2"})
        );

        // Before a resource it names has outputs, the manifest waits.
        let waiting = with_refs(
            json!({}),
            json!({"toy/v1": {"orders": {"bindingSecret": "orders-toy-binding"}, "audit": {"bindingSecret": "audit-toy-binding"}}}),
        );
        let plan =
            Renderer::new(&spec)
                .expect("a renderer")
                .render(&instance, &waiting, &BTreeMap::new());
        assert!(
            plan.problems
                .iter()
                .any(|p| matches!(p, crate::Problem::Waiting { .. })),
            "{:?}",
            plan.problems
        );
    }

    #[test]
    fn a_reference_is_refused_an_unknown_contract_an_unknown_key_and_a_secret_outside_a_secret() {
        let fine = template(json!({}), json!({}));

        let mut unknown = fine.clone();
        unknown.parameters.as_mut().expect("parameters")["properties"]["uses"]["items"]["properties"]
            ["toy"][EXTENSION] = json!("toy/v2");
        check(&unknown).expect("well formed");
        let refused = check_contracts(&unknown, toy).expect_err("no Contract toy-v2");
        assert_eq!(refused.reason, reason::UNKNOWN_CONTRACT, "{refused}");
        assert!(refused.message.contains("uses[*].toy"), "{refused}");

        let mut malformed = fine.clone();
        malformed.parameters.as_mut().expect("parameters")["properties"]["uses"]["items"]["properties"]
            ["toy"] = json!({"type": "integer", "x-appbahn-ref": "toy/v1"});
        assert_eq!(
            check(&malformed).expect_err("not a string").reason,
            reason::INVALID_SCHEMA
        );

        let key = template(
            json!({"port": "${refs['toy/v1']['a'].outputs.port}"}),
            json!({}),
        );
        let refused = check_contracts(&key, toy).expect_err("toy/v1 has no port");
        assert_eq!(refused.reason, reason::UNKNOWN_OUTPUT, "{refused}");

        let other = template(
            json!({"x": "${refs['other/v1']['a'].outputs.host}"}),
            json!({}),
        );
        let refused = check_contracts(&other, toy).expect_err("no parameter references other/v1");
        assert_eq!(refused.reason, reason::UNKNOWN_OUTPUT, "{refused}");

        let leaked = template(
            json!({"password": "${refs['toy/v1'][params.uses[0].toy].outputs.password}"}),
            json!({}),
        );
        let refused = check_contracts(&leaked, toy).expect_err("a secret in a ConfigMap");
        assert_eq!(refused.reason, reason::SECRET_OUTSIDE_SECRET, "{refused}");

        // A forEach does not read refs.
        let mut each = fine;
        each.manifests[0].for_each = Some("${refs['toy/v1'].map(n, n)}".to_owned());
        each.manifests[0].key = Some("${each}".to_owned());
        assert_eq!(
            check(&each).expect_err("forEach reads refs").reason,
            reason::INVALID_FOR_EACH
        );
    }

    fn parameters() -> Value {
        json!({"type": "object", "properties": {
            "mounts": {"type": "array", "items": {"type": "object", "properties": {
                "volume": {"type": "string", "x-appbahn-ref": "volume/v1"},
                "path": {"type": "string"},
            }}},
            "cache": {"type": "string", "x-appbahn-ref": "redis/v1"},
            "queues": {"type": "object", "additionalProperties": {"type": "string", "x-appbahn-ref": "kafka-topic/v1"}},
        }})
    }

    #[test]
    fn a_schema_declares_references_in_objects_lists_and_maps() {
        let found: Vec<_> = declared(&parameters())
            .iter()
            .map(|d| (d.path(), d.contract.clone()))
            .collect();
        assert_eq!(
            found,
            [
                ("cache".to_owned(), "redis/v1".to_owned()),
                ("mounts[*].volume".to_owned(), "volume/v1".to_owned()),
                ("queues[*]".to_owned(), "kafka-topic/v1".to_owned()),
            ]
        );
        let mut crd = parameters();
        strip(&mut crd);
        assert!(!crd.to_string().contains(EXTENSION), "{crd}");
    }

    #[test]
    fn an_instance_names_each_resource_once_with_the_first_parameter_naming_it() {
        let spec = json!({
            "mounts": [
                {"volume": "media", "path": "/a"},
                {"volume": "data", "path": "/b"},
                {"volume": "media", "path": "/c"},
                {"volume": "Not A Name", "path": "/d"},
            ],
            "queues": {"in": "orders"},
        });
        let found: Vec<_> = references(&parameters(), &spec)
            .into_iter()
            .map(|r| (r.contract, r.name, r.parameter))
            .collect();
        assert_eq!(
            found,
            [
                (
                    "kafka-topic/v1".to_owned(),
                    "orders".to_owned(),
                    "queues[\"in\"]".to_owned()
                ),
                (
                    "volume/v1".to_owned(),
                    "data".to_owned(),
                    "mounts[1].volume".to_owned()
                ),
                (
                    "volume/v1".to_owned(),
                    "media".to_owned(),
                    "mounts[0].volume".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn refs_has_every_contract_and_rides_in_deps_under_a_key_no_slot_has() {
        let contracts = contracts(&parameters());
        let reference = Reference {
            contract: "volume/v1".into(),
            name: "media".into(),
            parameter: "mounts[0].volume".into(),
        };
        let given = Filled {
            outputs: Some(BTreeMap::from([("claimName".into(), "media".into())])),
            binding_secret: "media-volume-binding".into(),
        };
        let refs = value(&contracts, &[(reference, given)]);
        assert_eq!(
            refs,
            json!({
                "kafka-topic/v1": {},
                "redis/v1": {},
                "volume/v1": {"media": {"bindingSecret": "media-volume-binding", "outputs": {"claimName": "media"}}},
            })
        );
        let deps = with_refs(json!({"db": {"bindingSecret": "x"}}), refs.clone());
        assert_eq!(split(&deps), (json!({"db": {"bindingSecret": "x"}}), refs));
        assert_eq!(split(&Value::Null), (json!({}), json!({})));
    }

    #[test]
    fn a_read_of_refs_reaches_the_outputs_of_its_contract() {
        let contracts = BTreeSet::from(["volume/v1".to_owned(), "redis/v1".to_owned()]);
        let reached = |expr: &str| {
            reads_past_keys(expr)
                .iter()
                .flat_map(|r| super::reached(&contracts, r))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            reached("refs['volume/v1'][m.volume].outputs.claimName"),
            [("volume/v1".to_owned(), Some("claimName".to_owned()))]
        );
        assert_eq!(
            reached("refs[?'volume/v1'][?n].?outputs.?accessMode.orValue('')"),
            [("volume/v1".to_owned(), Some("accessMode".to_owned()))]
        );
        assert_eq!(
            reached("refs['redis/v1'][n]"),
            [("redis/v1".to_owned(), None)]
        );
        assert_eq!(reached("refs['redis/v1'][n].bindingSecret"), []);
        assert_eq!(reached("size(refs['redis/v1'])"), []);
        assert_eq!(reached("refs['volume/v1'].map(n, n)"), []);
        assert_eq!(
            reached("refs[c][n].outputs.uri"),
            [
                ("redis/v1".to_owned(), Some("uri".to_owned())),
                ("volume/v1".to_owned(), Some("uri".to_owned())),
            ]
        );
    }
}
