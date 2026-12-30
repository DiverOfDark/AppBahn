//! How two environments of a project differ, as one person may see them:
//! the instances one has and the other does not, matched by kind and name,
//! and for each instance both have, the parameters whose values differ, the
//! template version each runs and the slots filled differently.
//!
//! Parameters are compared by their effective value: the spec, with the
//! defaults of its template's schema applied. What `spec.dependencies`
//! names is compared as wiring. A secret parameter never sits in a spec,
//! and its Secret is never read, so it is listed as not compared; a value at
//! a secret parameter's path shows only as differing.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use appbahn_api::{ANY_SLOT, ResourceTemplate};
use kube::ResourceExt;
use kube::api::DynamicObject;
use serde::Serialize;
use serde_json::{Map, Value};
use utoipa::ToSchema;

/// The schema keyword that marks a parameter secret.
const SECRET: &str = "x-appbahn-secret";

/// The field of a spec that fills the template's slots.
const DEPENDENCIES: &str = "dependencies";

/// How two environments differ.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentDiff {
    /// The project both environments are of.
    pub project: String,
    pub from: Compared,
    #[serde(rename = "with")]
    pub to: Compared,
    /// The instances that differ, by kind, then name.
    pub instances: Vec<InstanceDiff>,
    /// The instances that are the same in both, by kind, then name.
    pub same: Vec<SameInstance>,
}

/// One of the two environments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Compared {
    /// Its name, such as `dev`.
    pub environment: String,
    pub namespace: String,
}

/// Whether an environment has an instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum Presence {
    Present,
    Absent,
    /// The person may not list its kind there, so cannot tell.
    Hidden,
}

/// An instance that differs between the two environments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstanceDiff {
    pub kind: String,
    /// Its kind's CRD name, `<plural>.<group>`.
    pub crd: String,
    pub name: String,
    pub from: Presence,
    #[serde(rename = "with")]
    pub to: Presence,
    /// The permission the person lacks to see it in the environment where
    /// it is hidden, such as `list postgres.templates.appbahn.cloud in shop-prod`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<String>,
    /// The template version each runs, when both have it and they differ.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub versions: Option<Versions>,
    /// The parameters whose values differ, by path.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<ParameterDiff>,
    /// The slots, and entries of slots, filled differently.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<SlotDiff>,
    /// The template's secret parameters, by path, which are not compared.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub uncompared: Vec<String>,
}

/// An instance the same in both.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SameInstance {
    pub kind: String,
    pub crd: String,
    pub name: String,
    /// The template's secret parameters, by path, which are not compared.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub uncompared: Vec<String>,
}

/// The template version that last rendered the instance in each.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Versions {
    pub from: String,
    #[serde(rename = "with")]
    pub to: String,
}

/// A parameter whose value differs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct ParameterDiff {
    /// Its path in the spec, such as `env.LOG_LEVEL`.
    pub path: String,
    /// Whether the template marks it secret: neither value is given.
    pub secret: bool,
    /// Its value in each, a string as it is, any other value as JSON; none
    /// when the spec has none, or the parameter is secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(rename = "with", skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// A slot, or an entry of one, filled differently.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct SlotDiff {
    pub slot: String,
    /// The entry's name, in a slot of several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// What fills it in each; none when it is empty there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Filler>,
    #[serde(rename = "with", skip_serializing_if = "Option::is_none")]
    pub to: Option<Filler>,
}

/// What fills a slot.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
pub struct Filler {
    pub kind: String,
    pub name: String,
    /// Its namespace, for one of another namespace than the instance's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
}

/// One environment as the person sees it: the instances of each kind they
/// may list in its namespace, and the permission they lack for the others.
pub struct Side<'a> {
    pub environment: &'a str,
    pub namespace: &'a str,
    /// The instances there, by CRD name, of each kind the person may list.
    pub listed: BTreeMap<String, Vec<Arc<DynamicObject>>>,
    /// The permission the person lacks, by CRD name, for each kind they may
    /// not list there. A kind in neither map was not asked about, and is
    /// hidden without a permission named.
    pub denied: BTreeMap<String, String>,
}

/// How `from` and `to`, environments of `project`, differ; `template` gives
/// the template of each CRD name.
pub fn diff<'a>(
    project: &str,
    from: &Side<'_>,
    to: &Side<'_>,
    template: impl Fn(&str) -> Option<&'a ResourceTemplate>,
) -> EnvironmentDiff {
    // Each instance either side has or may have, by kind, then name.
    let mut keys: BTreeSet<(String, String, String)> = BTreeSet::new();
    for side in [from, to] {
        for (crd, objects) in &side.listed {
            for o in objects {
                keys.insert((kind_of(o), crd.clone(), o.name_any()));
            }
        }
    }
    let mut instances = Vec::new();
    let mut same = Vec::new();
    for (kind, crd, name) in keys {
        // Only a kind the person may list there can be absent: one they may
        // not, or were not asked about, is hidden.
        let presence = |side: &Side<'_>| match side.listed.get(&crd) {
            None => Presence::Hidden,
            Some(_) if find(side, &crd, &name).is_some() => Presence::Present,
            Some(_) => Presence::Absent,
        };
        let (a, b) = (presence(from), presence(to));
        let template = template(&crd);
        let schema = template
            .and_then(|t| t.spec.parameters.clone())
            .unwrap_or(Value::Null);
        let uncompared = secret_paths(&schema);
        // Whether a slot is a list of named entries, as the template declares
        // it; a slot it does not name is one of `*`'s.
        let multiple = |slot: &str| {
            template.is_some_and(|t| {
                t.spec
                    .requires
                    .get(slot)
                    .or_else(|| t.spec.requires.get(ANY_SLOT))
                    .is_some_and(|s| s.multiple)
            })
        };
        let mut entry = InstanceDiff {
            kind: kind.clone(),
            crd: crd.clone(),
            name: name.clone(),
            from: a,
            to: b,
            hidden: [(a, from), (b, to)]
                .into_iter()
                .find(|(p, _)| *p == Presence::Hidden)
                .and_then(|(_, side)| side.denied.get(&crd).cloned()),
            versions: None,
            parameters: Vec::new(),
            slots: Vec::new(),
            uncompared: Vec::new(),
        };
        if let (Some(x), Some(y)) = (find(from, &crd, &name), find(to, &crd, &name)) {
            entry.uncompared.clone_from(&uncompared);
            let (vx, vy) = (version(x), version(y));
            if vx != vy {
                entry.versions = Some(Versions { from: vx, to: vy });
            }
            entry.parameters = parameters(&schema, &x.data["spec"], &y.data["spec"], &multiple);
            entry.slots = slots(
                &wiring(from.namespace, &x.data["spec"], &multiple),
                &wiring(to.namespace, &y.data["spec"], &multiple),
            );
            if entry.versions.is_none() && entry.parameters.is_empty() && entry.slots.is_empty() {
                same.push(SameInstance {
                    kind,
                    crd,
                    name,
                    uncompared,
                });
                continue;
            }
        }
        instances.push(entry);
    }
    EnvironmentDiff {
        project: project.to_owned(),
        from: Compared {
            environment: from.environment.to_owned(),
            namespace: from.namespace.to_owned(),
        },
        to: Compared {
            environment: to.environment.to_owned(),
            namespace: to.namespace.to_owned(),
        },
        instances,
        same,
    }
}

/// The instance `name` of the kind generated as `crd` on `side`.
fn find<'s>(side: &'s Side<'_>, crd: &str, name: &str) -> Option<&'s Arc<DynamicObject>> {
    side.listed
        .get(crd)
        .and_then(|all| all.iter().find(|o| o.name_any() == name))
}

fn kind_of(object: &DynamicObject) -> String {
    object
        .types
        .as_ref()
        .map(|t| t.kind.clone())
        .unwrap_or_default()
}

/// The template version that last rendered an instance, empty until then.
fn version(object: &DynamicObject) -> String {
    object.data["status"]["templateVersion"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The paths of the secret parameters `schema` marks, joined by dots.
fn secret_paths(schema: &Value) -> Vec<String> {
    fn walk(node: &Value, at: &mut Vec<String>, out: &mut Vec<String>) {
        if node.get(SECRET) == Some(&Value::Bool(true)) {
            out.push(at.join("."));
            return;
        }
        if let Some(properties) = node.get("properties").and_then(Value::as_object) {
            for (key, child) in properties {
                at.push(key.clone());
                walk(child, at, out);
                at.pop();
            }
        }
    }
    let mut out = Vec::new();
    walk(schema, &mut Vec::new(), &mut out);
    out
}

/// Whether the parameter at `path` sits at or below one `schema` marks
/// secret.
fn is_secret(schema: &Value, path: &[String]) -> bool {
    let mut node = schema;
    for step in path {
        if node.get(SECRET) == Some(&Value::Bool(true)) {
            return true;
        }
        let next = node
            .get("properties")
            .and_then(|p| p.get(step.as_str()))
            .or_else(|| node.get("additionalProperties").filter(|a| a.is_object()))
            .or_else(|| node.get("items"));
        match next {
            Some(n) => node = n,
            None => return false,
        }
    }
    node.get(SECRET) == Some(&Value::Bool(true))
}

/// `value` with the defaults of `schema` applied, as the API server applies
/// a structural schema's: a property left out gets its default, and each
/// object present, or defaulted, gets its own properties' defaults.
fn with_defaults(schema: &Value, value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = map.clone();
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                for (key, child) in properties {
                    if !out.contains_key(key)
                        && let Some(default) = child.get("default")
                    {
                        out.insert(key.clone(), default.clone());
                    }
                }
            }
            let extra = schema.get("additionalProperties").filter(|a| a.is_object());
            for (key, child) in out.iter_mut() {
                let property = schema
                    .get("properties")
                    .and_then(|p| p.get(key.as_str()))
                    .or(extra);
                if let Some(property) = property {
                    *child = with_defaults(property, child);
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => match schema.get("items") {
            Some(item) => Value::Array(items.iter().map(|i| with_defaults(item, i)).collect()),
            None => value.clone(),
        },
        _ => value.clone(),
    }
}

/// The leaves of a spec, by path: each key of an object, down to a value
/// that is not an object, so an empty object is none, as a map left out
/// is; a list is one leaf. The references of
/// `dependencies` are left out: they are compared as wiring. `multiple` says
/// which slots are lists of named entries, whose references sit one level
/// deeper, so an entry may itself be named `ref`.
fn leaves(spec: &Value, multiple: &dyn Fn(&str) -> bool) -> BTreeMap<Vec<String>, Value> {
    fn walk(
        node: &Value,
        at: &mut Vec<String>,
        out: &mut BTreeMap<Vec<String>, Value>,
        multiple: &dyn Fn(&str) -> bool,
    ) {
        let wiring = at.first().is_some_and(|f| f == DEPENDENCIES)
            && at.last().is_some_and(|l| l == "ref")
            && at
                .get(1)
                .is_some_and(|slot| at.len() == if multiple(slot) { 4 } else { 3 });
        if wiring {
            return;
        }
        match node {
            Value::Object(map) => {
                for (key, child) in map {
                    at.push(key.clone());
                    walk(child, at, out, multiple);
                    at.pop();
                }
            }
            _ if at.is_empty() => {}
            _ => {
                out.insert(at.clone(), node.clone());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(spec, &mut Vec::new(), &mut out, multiple);
    out
}

/// A value as the diff shows it: a string as it is, any other as JSON.
fn shown(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// The parameters whose effective values differ between the specs `x` and
/// `y` of one template, whose schema is `schema`.
fn parameters(
    schema: &Value,
    x: &Value,
    y: &Value,
    multiple: &dyn Fn(&str) -> bool,
) -> Vec<ParameterDiff> {
    let empty = Value::Object(Map::new());
    let spec = |v: &Value| with_defaults(schema, if v.is_object() { v } else { &empty });
    let (a, b) = (leaves(&spec(x), multiple), leaves(&spec(y), multiple));
    let paths: BTreeSet<&Vec<String>> = a.keys().chain(b.keys()).collect();
    paths
        .into_iter()
        .filter(|p| a.get(*p) != b.get(*p))
        .map(|p| {
            let secret = is_secret(schema, p);
            let value = |side: &BTreeMap<Vec<String>, Value>| {
                (!secret).then(|| side.get(p).map(shown)).flatten()
            };
            ParameterDiff {
                path: p.join("."),
                secret,
                from: value(&a),
                to: value(&b),
            }
        })
        .collect()
}

/// What a spec's `dependencies` names, by slot and entry: each slot's
/// `ref`, and each `ref` of an entry of a slot `multiple` says is a list. A
/// resource of the instance's own namespace, `namespace`, carries none.
fn wiring(
    namespace: &str,
    spec: &Value,
    multiple: &dyn Fn(&str) -> bool,
) -> BTreeMap<(String, Option<String>), Filler> {
    let filler = |reference: &Value| -> Option<Filler> {
        let text = |f: &str| reference.get(f).and_then(Value::as_str).map(str::to_owned);
        Some(Filler {
            kind: text("kind")?,
            name: text("name")?,
            namespace: text("namespace").filter(|n| n != namespace),
        })
    };
    let mut out = BTreeMap::new();
    for (slot, value) in spec[DEPENDENCIES].as_object().into_iter().flatten() {
        if !multiple(slot) {
            if let Some(f) = value.get("ref").and_then(filler) {
                out.insert((slot.clone(), None), f);
            }
            continue;
        }
        for (entry, value) in value.as_object().into_iter().flatten() {
            if let Some(f) = value.get("ref").and_then(filler) {
                out.insert((slot.clone(), Some(entry.clone())), f);
            }
        }
    }
    out
}

/// The slots filled differently in `x` and `y`.
fn slots(
    x: &BTreeMap<(String, Option<String>), Filler>,
    y: &BTreeMap<(String, Option<String>), Filler>,
) -> Vec<SlotDiff> {
    let keys: BTreeSet<&(String, Option<String>)> = x.keys().chain(y.keys()).collect();
    keys.into_iter()
        .filter(|k| x.get(*k) != y.get(*k))
        .map(|(slot, entry)| {
            let key = (slot.clone(), entry.clone());
            SlotDiff {
                slot: slot.clone(),
                entry: entry.clone(),
                from: x.get(&key).cloned(),
                to: y.get(&key).cloned(),
            }
        })
        .collect()
}

/// The environment to compare the one of `namespace` with, among a
/// project's environments' namespaces in order: the next, or the one before
/// the last.
pub fn next(namespaces: &[String], namespace: &str) -> Option<String> {
    let at = namespaces.iter().position(|n| n == namespace)?;
    namespaces
        .get(at + 1)
        .or_else(|| at.checked_sub(1).and_then(|i| namespaces.get(i)))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CRD: &str = "webapps.templates.example.com";
    const DB: &str = "postgres.templates.example.com";

    fn template(parameters: Value) -> ResourceTemplate {
        serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceTemplate",
            "metadata": {"name": "webapp"},
            "spec": {
                "templateVersion": "1.0.0",
                "crd": {"group": "templates.example.com", "version": "v1", "kind": "WebApp", "plural": "webapps"},
                "parameters": parameters,
                "requires": {
                    "db": {"contract": "postgresql/v1"},
                    "events": {"contract": "kafka-topic/v1", "optional": true},
                    "cache": {"contract": "redis/v1", "optional": true},
                    "files": {"contract": "volume/v1", "optional": true, "multiple": true},
                    "topics": {"contract": "kafka-topic/v1", "optional": true, "multiple": true},
                },
                "manifests": [],
            },
        }))
        .expect("a template")
    }

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "replicas": {"type": "integer", "default": 1},
                "size": {"type": "string", "default": "small"},
                "env": {"type": "object", "additionalProperties": {"type": "string"}},
                "source": {"type": "object", "properties": {
                    "git": {"type": "object", "properties": {
                        "url": {"type": "string"},
                        "password": {"type": "string", "x-appbahn-secret": true},
                    }},
                }},
            },
        })
    }

    fn object(kind: &str, name: &str, version: &str, spec: Value) -> Arc<DynamicObject> {
        Arc::new(
            serde_json::from_value(json!({
                "apiVersion": "templates.example.com/v1", "kind": kind,
                "metadata": {"name": name, "namespace": "x"},
                "spec": spec,
                "status": {"templateVersion": version},
            }))
            .expect("an instance"),
        )
    }

    fn side<'a>(
        environment: &'a str,
        namespace: &'a str,
        listed: Vec<(&str, Arc<DynamicObject>)>,
        denied: &[&str],
    ) -> Side<'a> {
        let mut by_crd: BTreeMap<String, Vec<Arc<DynamicObject>>> = BTreeMap::new();
        for (crd, o) in listed {
            by_crd.entry(crd.to_owned()).or_default().push(o);
        }
        for crd in [CRD, DB] {
            if !denied.contains(&crd) {
                by_crd.entry(crd.to_owned()).or_default();
            }
        }
        Side {
            environment,
            namespace,
            listed: by_crd,
            denied: denied
                .iter()
                .map(|crd| ((*crd).to_owned(), format!("list {crd} in {namespace}")))
                .collect(),
        }
    }

    fn uses(db: &str, topic: &str) -> Value {
        json!({
            "db": {"ref": {"kind": "Postgres", "name": db}},
            "events": {"ref": {"kind": "KafkaTopic", "name": topic, "namespace": "data"}},
        })
    }

    fn compare(from: &Side<'_>, to: &Side<'_>) -> Value {
        let t = template(schema());
        let d = diff("shop", from, to, |crd| (crd == CRD).then_some(&t));
        serde_json::to_value(d).expect("json")
    }

    #[test]
    fn an_instance_one_environment_has_alone_shows_where_it_is() {
        let dev = side(
            "dev",
            "shop-dev",
            vec![(DB, object("Postgres", "scratch", "1.0.0", json!({})))],
            &[],
        );
        let prod = side("prod", "shop-prod", vec![], &[]);
        let d = compare(&dev, &prod);
        assert_eq!(
            d["instances"],
            json!([{"kind": "Postgres", "crd": DB, "name": "scratch", "from": "present", "with": "absent"}])
        );
        assert_eq!(
            d["from"],
            json!({"environment": "dev", "namespace": "shop-dev"})
        );
        assert_eq!(
            d["with"],
            json!({"environment": "prod", "namespace": "shop-prod"})
        );
        assert_eq!(d["same"], json!([]));
    }

    #[test]
    fn a_parameter_differs_by_its_effective_value_with_the_schema_defaults_applied() {
        let app = |spec: Value| object("WebApp", "shop", "1.0.0", spec);
        let dev = side(
            "dev",
            "shop-dev",
            vec![(
                CRD,
                app(json!({"size": "small", "env": {"LOG": "debug", "A": "1"}})),
            )],
            &[],
        );
        let prod = side(
            "prod",
            "shop-prod",
            vec![(
                CRD,
                app(json!({"replicas": 2, "env": {"LOG": "info", "A": "1", "B": "x"}})),
            )],
            &[],
        );
        let d = compare(&dev, &prod);
        // `size` is `small` in both, by default in prod; `A` is the same.
        assert_eq!(
            d["instances"][0]["parameters"],
            json!([
                {"path": "env.B", "secret": false, "with": "x"},
                {"path": "env.LOG", "secret": false, "from": "debug", "with": "info"},
                {"path": "replicas", "secret": false, "from": "1", "with": "2"},
            ])
        );
        assert_eq!(d["instances"][0]["from"], "present");
        assert_eq!(d["instances"][0]["with"], "present");
        assert!(d["instances"][0].get("versions").is_none());
        assert!(d["instances"][0].get("slots").is_none());
    }

    #[test]
    fn the_template_version_each_runs_shows_when_they_differ() {
        let dev = side(
            "dev",
            "shop-dev",
            vec![(
                DB,
                object("Postgres", "orders-db", "1.3.0", json!({"labels": {}})),
            )],
            &[],
        );
        let prod = side(
            "prod",
            "shop-prod",
            vec![(DB, object("Postgres", "orders-db", "1.2.0", json!({})))],
            &[],
        );
        let d = compare(&dev, &prod);
        assert_eq!(
            d["instances"][0]["versions"],
            json!({"from": "1.3.0", "with": "1.2.0"})
        );
        // An empty map is the same as one left out.
        assert!(d["instances"][0].get("parameters").is_none());
    }

    #[test]
    fn an_entry_named_ref_of_a_list_slot_is_an_entry_not_the_slot_s_reference() {
        let app = |spec: Value| object("WebApp", "shop", "1.0.0", spec);
        let topics = |first: &str| {
            json!({"dependencies": {"topics": {
                "ref": {"ref": {"kind": "KafkaTopic", "name": first}},
                "orders": {"ref": {"kind": "KafkaTopic", "name": "orders"}},
            }}})
        };
        let dev = side("dev", "shop-dev", vec![(CRD, app(topics("audit")))], &[]);
        let prod = side(
            "prod",
            "shop-prod",
            vec![(CRD, app(topics("audit-prod")))],
            &[],
        );
        let d = compare(&dev, &prod);
        assert_eq!(
            d["instances"][0]["slots"],
            json!([
                {"slot": "topics", "entry": "ref",
                 "from": {"kind": "KafkaTopic", "name": "audit"},
                 "with": {"kind": "KafkaTopic", "name": "audit-prod"}},
            ])
        );
        assert_eq!(
            d["instances"][0]["parameters"],
            Value::Null,
            "no parameter differs"
        );
        let same = side("prod", "shop-prod", vec![(CRD, app(topics("audit")))], &[]);
        assert_eq!(
            compare(&dev, &same)["instances"],
            json!([]),
            "the same entries are the same"
        );
    }

    #[test]
    fn a_slot_rewired_shows_what_fills_it_in_each_and_the_same_resource_by_name_is_the_same() {
        let app = |spec: Value| object("WebApp", "shop", "1.0.0", spec);
        let dev = side(
            "dev",
            "shop-dev",
            vec![(
                CRD,
                app(json!({"dependencies": {
                    "db": {"ref": {"kind": "Postgres", "name": "orders-db", "namespace": "shop-dev"}},
                    "events": {"ref": {"kind": "KafkaTopic", "name": "orders", "namespace": "data"}},
                    "cache": {"ref": {"kind": "Cache", "name": "c"}},
                }})),
            )],
            &[],
        );
        let prod = side(
            "prod",
            "shop-prod",
            vec![(
                CRD,
                app(json!({"dependencies": {
                    "db": {"ref": {"kind": "Postgres", "name": "orders-db"}, "mount": "/db"},
                    "events": {"ref": {"kind": "KafkaTopic", "name": "payments", "namespace": "data"}},
                    "files": {"uploads": {"ref": {"kind": "Volume", "name": "uploads"}}},
                }})),
            )],
            &[],
        );
        let d = compare(&dev, &prod);
        assert_eq!(
            d["instances"][0]["slots"],
            json!([
                {"slot": "cache", "from": {"kind": "Cache", "name": "c"}},
                {"slot": "events",
                 "from": {"kind": "KafkaTopic", "name": "orders", "namespace": "data"},
                 "with": {"kind": "KafkaTopic", "name": "payments", "namespace": "data"}},
                {"slot": "files", "entry": "uploads", "with": {"kind": "Volume", "name": "uploads"}},
            ])
        );
        // What else a slot holds is a parameter; its `ref` is not.
        assert_eq!(
            d["instances"][0]["parameters"],
            json!([{"path": "dependencies.db.mount", "secret": false, "with": "/db"}])
        );
    }

    #[test]
    fn a_secret_is_never_shown_only_that_it_differs_and_secret_parameters_are_not_compared() {
        let app = |password: &str| {
            object(
                "WebApp",
                "shop",
                "1.0.0",
                json!({"source": {"git": {"url": "https://git/shop", "password": password}}}),
            )
        };
        let dev = side("dev", "shop-dev", vec![(CRD, app("hunter2"))], &[]);
        let prod = side("prod", "shop-prod", vec![(CRD, app("swordfish"))], &[]);
        let d = compare(&dev, &prod);
        let text = d.to_string();
        assert!(
            !text.contains("hunter2") && !text.contains("swordfish"),
            "{text}"
        );
        assert_eq!(
            d["instances"][0]["parameters"],
            json!([{"path": "source.git.password", "secret": true}])
        );
        assert_eq!(
            d["instances"][0]["uncompared"],
            json!(["source.git.password"])
        );

        // As the cluster keeps them, the specs hold no secret: the
        // instances are the same, and the secret is listed as not compared.
        let plain = object(
            "WebApp",
            "shop",
            "1.0.0",
            json!({"source": {"git": {"url": "u"}}}),
        );
        let dev = side("dev", "shop-dev", vec![(CRD, plain.clone())], &[]);
        let prod = side("prod", "shop-prod", vec![(CRD, plain)], &[]);
        let d = compare(&dev, &prod);
        assert_eq!(d["instances"], json!([]));
        assert_eq!(
            d["same"],
            json!([{"kind": "WebApp", "crd": CRD, "name": "shop", "uncompared": ["source.git.password"]}])
        );
    }

    #[test]
    fn an_instance_of_a_kind_the_person_may_not_list_shows_as_not_visible_never_as_missing() {
        let dev = side(
            "dev",
            "shop-dev",
            vec![
                (DB, object("Postgres", "orders-db", "1.0.0", json!({}))),
                (CRD, object("WebApp", "shop", "1.0.0", json!({}))),
            ],
            &[],
        );
        // Bob may list neither kind in prod.
        let prod = side("prod", "shop-prod", vec![], &[CRD, DB]);
        let d = compare(&dev, &prod);
        assert_eq!(
            d["instances"],
            json!([
                {"kind": "Postgres", "crd": DB, "name": "orders-db", "from": "present", "with": "hidden",
                 "hidden": format!("list {DB} in shop-prod")},
                {"kind": "WebApp", "crd": CRD, "name": "shop", "from": "present", "with": "hidden",
                 "hidden": format!("list {CRD} in shop-prod")},
            ])
        );
        // Of a kind listed in neither, nothing shows.
        let dev = side("dev", "shop-dev", vec![], &[DB]);
        let d = compare(&dev, &prod);
        assert_eq!(d["instances"], json!([]));
        assert_eq!(d["same"], json!([]));
    }

    #[test]
    fn an_instance_of_a_kind_the_person_was_not_asked_about_shows_as_not_visible() {
        let dev = side(
            "dev",
            "shop-dev",
            vec![(CRD, object("WebApp", "shop", "1.0.0", json!({})))],
            &[],
        );
        // The kind came to the cache after prod's questions: prod neither
        // lists nor denies it.
        let mut prod = side("prod", "shop-prod", vec![], &[]);
        prod.listed.remove(CRD);
        let d = compare(&dev, &prod);
        assert_eq!(
            d["instances"],
            json!([{"kind": "WebApp", "crd": CRD, "name": "shop", "from": "present", "with": "hidden"}])
        );
    }

    #[test]
    fn instances_that_are_the_same_fold_away_by_name() {
        let both = |name: &str| {
            object(
                "WebApp",
                name,
                "1.0.0",
                json!({"dependencies": uses("orders-db", "orders")}),
            )
        };
        let dev = side(
            "dev",
            "shop-dev",
            vec![(CRD, both("a")), (CRD, both("b"))],
            &[],
        );
        let prod = side(
            "prod",
            "shop-prod",
            vec![(CRD, both("b")), (CRD, both("a"))],
            &[],
        );
        let d = compare(&dev, &prod);
        assert_eq!(d["instances"], json!([]));
        let names: Vec<&str> = d["same"]
            .as_array()
            .expect("same")
            .iter()
            .filter_map(|s| s["name"].as_str())
            .collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn the_environment_compared_with_is_the_next_or_for_the_last_the_one_before() {
        let all = ["d".to_owned(), "s".to_owned(), "p".to_owned()];
        assert_eq!(next(&all, "d").as_deref(), Some("s"));
        assert_eq!(next(&all, "p").as_deref(), Some("s"));
        assert_eq!(next(&all[..1], "d"), None);
        assert_eq!(next(&all, "x"), None);
    }
}
