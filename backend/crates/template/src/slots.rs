//! Slots: the other resources an instance uses. A template's `requires`
//! names each slot and the contract of what fills it; an instance fills it
//! in `spec.dependencies.<slot>` with `ref`, the kind and name of an
//! existing resource of its namespace or of a namespace that grants it. A
//! slot with `multiple: true` is a map of entries, each under a name of its
//! own.
//!
//! Expressions read what fills a slot as `deps.<slot>`: its `outputs` by
//! key and the name of its `bindingSecret`. A list slot is a map from each
//! entry's name to the entry, which also has its `name`: `forEach` over it
//! renders one object per entry, in the order of their names, and
//! `deps.<slot>.<entry>` reads one.
//!
//! The slot `*` takes any number of resources instead, each under a name
//! the instance gives it, `spec.dependencies.<name>`, and of the contract
//! its template provides, unless the slot names one. Expressions read each
//! as `deps.<name>`, as they read a slot.

use std::collections::BTreeMap;
use std::sync::Arc;

use appbahn_api::{ANY_SLOT, Slot};
use appbahn_cel::{ObjectType, Type};
use serde_json::{Map, Value, json};

use crate::secrets::Read;

/// The variable expressions read the slots from.
pub const DEPS: &str = "deps";

/// The resource that fills a slot, or an entry of a list slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The slot.
    pub slot: String,
    /// The entry's name, in a list slot.
    pub entry: Option<String>,
    /// The kind of the resource that fills it.
    pub kind: String,
    /// Its name, in the instance's namespace or in `namespace`.
    pub name: String,
    /// Its namespace, when the `ref` names one.
    pub namespace: Option<String>,
}

impl Entry {
    /// The namespace of the resource that fills it, for a `ref` to a
    /// namespace other than `own`, the instance's.
    pub fn elsewhere(&self, own: &str) -> Option<&str> {
        self.namespace.as_deref().filter(|ns| *ns != own)
    }

    /// The slot and entry, for messages: `slot "db"` or `slot "topics"
    /// entry "orders"`.
    pub fn place(&self) -> String {
        match &self.entry {
            Some(entry) => format!("slot {:?} entry {entry:?}", self.slot),
            None => format!("slot {:?}", self.slot),
        }
    }
}

/// The slot `slot` names: the template's slot of that name, or `*`, which
/// takes resources of any name.
pub fn declared<'a>(requires: &'a BTreeMap<String, Slot>, slot: &str) -> Option<&'a Slot> {
    requires.get(slot).or_else(|| requires.get(ANY_SLOT))
}

/// The entries an instance, as JSON, fills its template's slots with, slot
/// by slot and a list slot's entries in the order of their names; with the slot
/// `*`, each resource under its own name, as a slot of that name. A slot
/// the template does not have, and an entry without a `ref` naming a kind
/// and a name, which the generated kind's schema refuses, are left out.
pub fn entries(requires: &BTreeMap<String, Slot>, instance: &Value) -> Vec<Entry> {
    let dependencies = &instance["spec"]["dependencies"];
    let mut out = Vec::new();
    if requires.contains_key(ANY_SLOT) {
        for (slot, filled) in dependencies.as_object().into_iter().flatten() {
            if requires.contains_key(slot) || !is_name(slot) {
                continue;
            }
            if let Some((kind, name, namespace)) = reference(filled) {
                out.push(Entry {
                    slot: slot.clone(),
                    entry: None,
                    kind,
                    name,
                    namespace,
                });
            }
        }
    }
    for (slot, declared) in requires {
        if slot == ANY_SLOT {
            continue;
        }
        let filled = &dependencies[slot.as_str()];
        if declared.multiple {
            for (name, item) in filled.as_object().into_iter().flatten() {
                if let Some((kind, target, namespace)) = reference(item) {
                    out.push(Entry {
                        slot: slot.clone(),
                        entry: Some(name.to_owned()),
                        kind,
                        name: target,
                        namespace,
                    });
                }
            }
        } else if let Some((kind, name, namespace)) = reference(filled) {
            out.push(Entry {
                slot: slot.clone(),
                entry: None,
                kind,
                name,
                namespace,
            });
        }
    }
    out
}

/// A name a template gives a slot, or an instance a resource in the slot
/// `*`: a lowercase letter, then lowercase letters and digits, at most 63,
/// so it is a CEL identifier and part of the names of what an instance
/// creates for it.
pub fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.len() <= 63
}

/// The kind, name and namespace, if any, a slot's `ref` names.
fn reference(value: &Value) -> Option<(String, String, Option<String>)> {
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let r = value.get("ref")?;
    Some((text(&r["kind"])?, text(&r["name"])?, text(&r["namespace"])))
}

/// The slots that are not optional and that the instance leaves empty.
pub fn unfilled<'a>(requires: &'a BTreeMap<String, Slot>, entries: &[Entry]) -> Vec<&'a str> {
    requires
        .iter()
        .filter(|(slot, s)| {
            *slot != ANY_SLOT
                && !s.optional
                && !s.multiple
                && !entries.iter().any(|e| &e.slot == *slot)
        })
        .map(|(slot, _)| slot.as_str())
        .collect()
}

/// What a resource that fills a slot gives expressions: its outputs, once
/// it wrote them, and the name of its binding Secret for the slot's
/// contract.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filled {
    /// The outputs, by key.
    pub outputs: Option<BTreeMap<String, String>>,
    /// The binding Secret's name.
    pub binding_secret: String,
}

impl Filled {
    /// What an expression reads of it: `bindingSecret`, and `outputs` when
    /// known.
    pub(crate) fn value(&self) -> Value {
        let mut one = json!({"bindingSecret": self.binding_secret});
        if let Some(outputs) = &self.outputs {
            one["outputs"] = json!(outputs);
        }
        one
    }

    /// The type of [`Filled::value`], named `name`.
    pub(crate) fn object_type(name: String) -> Type {
        let one = ObjectType::new(
            name,
            BTreeMap::from([
                (
                    "outputs".to_owned(),
                    Type::Map(Box::new(Type::String), Box::new(Type::String)),
                ),
                ("bindingSecret".to_owned(), Type::String),
            ]),
        );
        Type::Object(Arc::new(one))
    }
}

/// Whether a step of a read's path may be `name`: it is, or the expression
/// computes it (`None`).
pub(crate) fn is(step: &Option<String>, name: &str) -> bool {
    step.as_deref().is_none_or(|s| s == name)
}

/// The outputs a read reaches from the path `rest` below what fills a slot
/// or a reference: the key it reads, or `None` for all of them; nothing
/// when it only counts them, tests them or goes over their keys.
pub(crate) fn below(read: &Read, rest: &[Option<String>]) -> Option<Option<String>> {
    match rest {
        [] => (!read.counted).then_some(None),
        [field] if is(field, "outputs") => (!read.counted).then_some(None),
        [field, key, ..] if is(field, "outputs") => Some(key.clone()),
        _ => None,
    }
}

/// The value of `deps` for these entries, each with what it gives: a slot
/// the instance leaves empty is absent, and a list slot is a map from each
/// entry's name to the entry.
pub fn value(requires: &BTreeMap<String, Slot>, filled: &[(Entry, Filled)]) -> Value {
    let mut deps = Map::new();
    for (slot, declared) in requires {
        if declared.multiple {
            deps.insert(slot.clone(), json!({}));
        }
    }
    for (entry, given) in filled {
        let mut one = given.value();
        match &entry.entry {
            Some(name) => {
                one["name"] = json!(name);
                if let Some(Value::Object(list)) = deps.get_mut(&entry.slot) {
                    list.insert(name.clone(), one);
                }
            }
            None => {
                deps.insert(entry.slot.clone(), one);
            }
        }
    }
    Value::Object(deps)
}

/// The schema of `spec.dependencies` in the generated kind: a field per
/// slot, filled with `ref`, and for a list slot a map of entries, each
/// under its name; with the slot `*`, a field of any name per resource. A
/// template without slots gets an object with no `properties` at all: the
/// API server drops an empty map, and a generated CRD must read back as it
/// was written.
pub fn schema(requires: &BTreeMap<String, Slot>) -> Value {
    let filled = || {
        json!({
            "type": "object",
            "required": ["ref"],
            "properties": {
                "ref": {
                    "type": "object",
                    "description": "An existing resource whose template provides the slot's contract: of this namespace, or of the namespace named, which must grant it to this one with a ResourceGrant.",
                    "required": ["kind", "name"],
                    "properties": {
                        "kind": {"type": "string"},
                        "name": {"type": "string"},
                        "namespace": {"type": "string"},
                    },
                },
                "mount": {
                    "type": "string",
                    "description": "Where an app mounts the binding Secret, in servicebinding.io's file layout.",
                    "maxLength": 1024,
                    "pattern": "^/",
                },
            },
        })
    };
    let contract = |declared: &Slot| {
        declared
            .contract
            .clone()
            .unwrap_or_else(|| "its template provides".to_owned())
    };
    let properties: Map<String, Value> = requires
        .iter()
        .filter(|(slot, _)| *slot != ANY_SLOT)
        .map(|(slot, declared)| {
            let description = format!(
                "What fills the slot {slot}, of the contract {}.",
                contract(declared)
            );
            let schema = if declared.multiple {
                json!({
                    "type": "object",
                    "description": format!("{description} Each entry under a name of its own."),
                    "maxProperties": 50,
                    "additionalProperties": filled(),
                    "x-kubernetes-validations": [{
                        "rule": "self.all(k, k.matches('^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$'))",
                        "message": "an entry's name is lowercase letters, digits and -, starting and ending with a letter or digit, at most 63",
                    }],
                })
            } else {
                let mut one = filled();
                one["description"] = json!(description);
                one
            };
            (slot.clone(), schema)
        })
        .collect();
    let mut schema = json!({
        "type": "object",
        "description": "The resources this one uses, by slot.",
    });
    if let Some(any) = requires.get(ANY_SLOT) {
        let mut one = filled();
        one["description"] = json!(format!(
            "A resource this one uses, of the contract {}, under a name expressions read it by as deps.<name>.",
            any.contract.as_deref().unwrap_or("its template provides")
        ));
        schema["description"] = json!(
            "The resources this one uses, each under a name of its own: a lowercase letter, then lowercase letters and digits."
        );
        schema["maxProperties"] = json!(50);
        schema["additionalProperties"] = one;
        schema["x-kubernetes-validations"] = json!([{
            "rule": "self.all(k, k.matches('^[a-z][a-z0-9]{0,62}$'))",
            "message": "a dependency's name is a lowercase letter, then lowercase letters and digits, at most 63",
        }]);
    }
    if !properties.is_empty() {
        schema["properties"] = Value::Object(properties);
    }
    schema
}

/// The slots' outputs a read may reach, each as its slot and the key it
/// reads, or `None` for all of them: `deps.db.outputs.host` reaches `db`'s
/// `host`. A key the expression computes may be any key, so
/// `deps.topics[params.topic].outputs.password` reaches `topics`'
/// `password`, and `deps.db[params.field]` all of `db`'s outputs. A read
/// that stops above the outputs, as `deps.db` or `deps.topics`, reaches all
/// of them, unless the expression only counts it, tests it or goes over its
/// keys, as `size(deps.topics)` does. In a manifest with `forEach` over the
/// list slot `each`, `each` is an entry of it.
pub(crate) fn reached(
    requires: &BTreeMap<String, Slot>,
    each: Option<&str>,
    read: &Read,
) -> Vec<(String, Option<String>)> {
    // Below an entry, which holds the outputs.
    let below = |rest: &[Option<String>]| below(read, rest);
    match read.root {
        DEPS => {
            let Some((first, rest)) = read.path.split_first() else {
                if read.counted {
                    return Vec::new();
                }
                return requires.keys().map(|slot| (slot.clone(), None)).collect();
            };
            // Any name not a slot's is a resource of the slot `*`.
            let any = requires.contains_key(ANY_SLOT)
                && first.as_ref().is_none_or(|f| !requires.contains_key(f));
            requires
                .iter()
                .filter(|(slot, _)| is(first, slot) || (*slot == ANY_SLOT && any))
                .filter_map(|(slot, declared)| {
                    // A list slot's entry comes first.
                    let rest = match declared.multiple {
                        true => rest.get(1..).unwrap_or_default(),
                        false => rest,
                    };
                    Some((slot.clone(), below(rest)?))
                })
                .collect()
        }
        "each" => each
            .filter(|slot| requires.contains_key(*slot))
            .and_then(|slot| Some((slot.to_owned(), below(&read.path)?)))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

/// The type of `deps`: an object with a field per slot, whose `outputs` are
/// a map from key to text, or, with `keys`, an object with the keys of the
/// slot's contract. With the slot `*`, a map from each resource's name to
/// what it gives.
pub(crate) fn deps_type(
    requires: &BTreeMap<String, Slot>,
    keys: impl Fn(&str) -> Option<Vec<String>>,
) -> Type {
    if requires.contains_key(ANY_SLOT) {
        return Type::Map(
            Box::new(Type::String),
            Box::new(Filled::object_type(format!("{DEPS}.@any"))),
        );
    }
    let fields = requires
        .iter()
        .map(|(slot, declared)| {
            let outputs = match keys(slot) {
                Some(keys) => Type::Object(Arc::new(ObjectType::new(
                    format!("{DEPS}.{slot}.outputs"),
                    keys.into_iter().map(|k| (k, Type::String)).collect(),
                ))),
                None => Type::Map(Box::new(Type::String), Box::new(Type::String)),
            };
            let mut one = BTreeMap::from([
                ("outputs".to_owned(), outputs),
                ("bindingSecret".to_owned(), Type::String),
            ]);
            let ty = if declared.multiple {
                one.insert("name".to_owned(), Type::String);
                let entry = ObjectType::new(format!("{DEPS}.{slot}.@entry"), one);
                Type::Map(
                    Box::new(Type::String),
                    Box::new(Type::Object(Arc::new(entry))),
                )
            } else {
                Type::Object(Arc::new(ObjectType::new(format!("{DEPS}.{slot}"), one)))
            };
            (slot.clone(), ty)
        })
        .collect();
    Type::Object(Arc::new(ObjectType::new(DEPS, fields)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::reason;
    use crate::{Renderer, Secrets, check, check_contracts};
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

    /// A template with a slot `db` and a list slot `topics`, both of the
    /// contract `toy/v1`, and these manifests.
    fn consumer(manifests: Value) -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Shop", "plural": "shops", "version": "v1"},
            "templateVersion": "1.0.0",
            "requires": {
                "db": {"contract": "toy/v1"},
                "cache": {"contract": "toy/v1", "optional": true},
                "topics": {"contract": "toy/v1", "multiple": true},
            },
            "manifests": manifests,
        }))
        .expect("a template")
    }

    fn config(data: Value) -> Value {
        json!([{"id": "config", "template": {
            "apiVersion": "v1", "kind": "ConfigMap",
            "metadata": {"name": "${resource.metadata.name}"},
            "data": data,
        }}])
    }

    /// What fills `db` and two entries of `topics`.
    fn deps() -> Value {
        json!({
            "db": {"bindingSecret": "orders-db-toy-binding", "outputs": {"host": "orders-db", "password": "pw"}},
            "topics": {
                "orders": {"name": "orders", "bindingSecret": "orders-toy-binding", "outputs": {"host": "orders-host", "password": "o"}},
                "audit": {"name": "audit", "bindingSecret": "audit-toy-binding", "outputs": {"host": "audit-host", "password": "a"}},
            },
        })
    }

    fn shop() -> Value {
        json!({"metadata": {"name": "shop", "namespace": "prod"}, "spec": {}})
    }

    #[test]
    fn a_slot_names_a_contract_with_an_optional_flag_and_an_unknown_contract_is_refused_naming_it()
    {
        let spec = consumer(config(json!({})));
        assert!(spec.requires["cache"].optional);
        assert!(!spec.requires["db"].optional);
        check(&spec).expect("the slots are well formed");
        check_contracts(&spec, toy).expect("every slot's contract exists");
        let unknown = check_contracts(&spec, |_| None).expect_err("no contract");
        assert_eq!(unknown.reason, reason::UNKNOWN_CONTRACT);
        assert!(unknown.message.contains("slot \"cache\""), "{unknown}");
        assert_eq!(
            unknown.at,
            crate::path::at!["requires", "cache", "contract"]
        );

        let mut malformed = spec.clone();
        malformed.requires.get_mut("db").expect("db").contract = Some("toy".into());
        assert_eq!(
            check(&malformed).expect_err("malformed").reason,
            reason::INVALID_SLOT
        );
        let mut named = spec;
        let db = named.requires.remove("db").expect("db");
        named.requires.insert("Db_1".into(), db);
        assert_eq!(
            check(&named).expect_err("a bad name").reason,
            reason::INVALID_SLOT
        );
    }

    #[test]
    fn deps_give_a_slots_outputs_and_binding_secret_and_a_key_the_contract_lacks_is_refused() {
        let spec = consumer(config(json!({
            "host": "${deps.db.outputs.host}",
            "binding": "${deps.db.bindingSecret}",
        })));
        check_contracts(&spec, toy).expect("accepted");
        let renderer = Renderer::new(&spec).expect("a renderer");
        let objects = renderer
            .render_manifest_with(
                "config",
                &shop(),
                &deps(),
                &BTreeMap::new(),
                &Secrets::new(),
            )
            .expect("rendered");
        assert_eq!(
            objects[0].object["data"],
            json!({"host": "orders-db", "binding": "orders-db-toy-binding"})
        );
        // Before the slot has outputs, the manifest waits for them.
        let waiting = renderer
            .render_manifest_with(
                "config",
                &shop(),
                &json!({"db": {"bindingSecret": "orders-db-toy-binding"}, "topics": {}}),
                &BTreeMap::new(),
                &Secrets::new(),
            )
            .expect_err("no outputs yet");
        assert!(
            matches!(waiting, crate::Problem::Waiting { .. }),
            "{waiting:?}"
        );

        let wrong = consumer(config(json!({"host": "${deps.db.outputs.hostname}"})));
        check(&wrong).expect("only the contract knows its keys");
        let refused = check_contracts(&wrong, toy).expect_err("an unknown key");
        assert_eq!(refused.reason, reason::UNKNOWN_OUTPUT);
        assert!(refused.message.contains("\"hostname\""), "{refused}");
        assert!(refused.message.contains("toy/v1"), "{refused}");
        let entry = consumer(config(
            json!({"host": "${deps.topics.orders.outputs.port}"}),
        ));
        assert_eq!(
            check_contracts(&entry, toy)
                .expect_err("an unknown key")
                .reason,
            reason::UNKNOWN_OUTPUT
        );
        let unknown_slot = consumer(config(json!({"host": "${deps.queue.outputs.host}"})));
        assert_eq!(
            check(&unknown_slot).expect_err("no such slot").reason,
            reason::INVALID_EXPRESSION
        );
        // A secret output lands only in a Secret.
        let leaked = consumer(config(json!({"password": "${deps.db.outputs.password}"})));
        assert_eq!(
            check_contracts(&leaked, toy)
                .expect_err("a secret in a ConfigMap")
                .reason,
            reason::SECRET_OUTSIDE_SECRET
        );
        let kept = consumer(json!([{"id": "pw", "template": {
            "apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": "${resource.metadata.name}-pw"},
            "stringData": {"password": "${deps.db.outputs.password}"},
        }}]));
        check_contracts(&kept, toy).expect("a secret in a Secret");
    }

    #[test]
    fn a_list_slot_holds_its_entries_and_one_is_read_by_name() {
        let mut manifests = config(json!({
            "orders": "${deps.topics.orders.outputs.host}",
            "count": "${string(size(deps.topics))}",
            "names": "${deps.topics.map(n, deps.topics[n].name).join(',')}",
        }));
        manifests.as_array_mut().expect("a list").push(json!({
            "id": "topics", "forEach": "${deps.topics}", "key": "${each.name}",
            "template": {
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "${resource.metadata.name}-${each.name}"},
                "data": {"host": "${each.outputs.host}", "binding": "${each.bindingSecret}"},
            },
        }));
        let spec = consumer(manifests);
        check_contracts(&spec, toy).expect("accepted");
        let renderer = Renderer::new(&spec).expect("a renderer");
        let plan = renderer.render(&shop(), &deps(), &BTreeMap::new());
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        assert_eq!(
            plan.objects[0].object["data"],
            json!({"orders": "orders-host", "count": "2", "names": "audit,orders"})
        );
        let per_entry: Vec<_> = plan.objects[1..]
            .iter()
            .map(|o| {
                (
                    o.key.clone().unwrap_or_default(),
                    o.object["data"]["host"].clone(),
                )
            })
            .collect();
        assert_eq!(
            per_entry,
            [
                ("audit".to_owned(), json!("audit-host")),
                ("orders".to_owned(), json!("orders-host"))
            ]
        );
        assert_eq!(
            renderer.keys("topics", &shop(), &deps()),
            Ok(Some(vec!["audit".to_owned(), "orders".to_owned()]))
        );
        // Only a list slot is a forEach's list, and a key reads only each.
        let mut over_single = spec.clone();
        over_single.manifests[1].for_each = Some("${deps.db}".into());
        assert_eq!(
            check(&over_single).expect_err("not a list").reason,
            reason::INVALID_FOR_EACH
        );
        let mut keyed = spec;
        keyed.manifests[1].key = Some("${each.name}-${deps.db.outputs.host}".into());
        assert_eq!(
            check(&keyed).expect_err("a key reads deps").reason,
            reason::INVALID_FOR_EACH
        );
    }

    /// Whether the check of the slots' contracts refuses a secret output in
    /// `manifests`, and the rejection when it does.
    fn leaks(manifests: Value) -> Option<crate::Rejection> {
        let spec = consumer(manifests);
        check_contracts(&spec, toy).err()
    }

    /// The manifests of [`consumer`] with a `forEach` over `topics` that
    /// has the key `key` and the data `data`.
    fn per_topic(key: &str, data: Value) -> Value {
        json!([{
            "id": "topics", "forEach": "${deps.topics}", "key": key,
            "template": {
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "${resource.metadata.name}-${each.name}"},
                "data": data,
            },
        }])
    }

    #[test]
    fn a_secret_output_read_by_a_computed_key_or_a_whole_slot_is_refused() {
        let refused = [
            config(json!({"pw": "${deps.topics[resource.metadata.name].outputs.password}"})),
            config(json!({"pw": "${deps[resource.metadata.name].outputs.password}"})),
            config(json!({"pw": "${deps.db['outputs'][resource.metadata.name]}"})),
            config(json!({"pw": "${deps.db[resource.metadata.name].password}"})),
            config(json!({"pw": "${string(deps.db)}"})),
            config(json!({"pw": "${[deps.db][0].outputs.password}"})),
            // An entry of `topics` named bindingSecret.
            config(json!({"pw": "${string(deps[resource.metadata.name].bindingSecret)}"})),
            config(json!({"pw": "${string(deps)}"})),
            config(json!({"pw": "${string(deps.topics.orders)}"})),
            config(
                json!({"pw": "${deps.topics.map(n, deps.topics[n].outputs.password).join(',')}"}),
            ),
            config(json!({"pw": "${string(deps.topics.map(n, deps.topics[n]))}"})),
            config(json!({"pw": "${string(deps.topics.all(n, t, t.outputs.password == 'x'))}"})),
            per_topic(
                "${each.name}",
                json!({"pw": "${each[resource.metadata.name].password}"}),
            ),
            per_topic("${each.name}", json!({"pw": "${each['outputs'].password}"})),
            per_topic("${each.name}", json!({"pw": "${string(each)}"})),
        ];
        for manifests in refused {
            let data = manifests[0]["template"]["data"].clone();
            let r = leaks(manifests).unwrap_or_else(|| panic!("{data} is accepted"));
            assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET, "{data}: {r}");
            assert!(r.message.contains("of the slot"), "{data}: {r}");
        }

        // Reading a whole slot only to count it, test it or go over its
        // names reads no output.
        let accepted = [
            config(json!({
                "count": "${string(size(deps.topics))}",
                "also": "${string(deps.topics.size())}",
                "cache": "${has(deps.cache) ? deps.cache.outputs.host : ''}",
                "names": "${deps.topics.map(n, deps.topics[n].name).join(',')}",
                "some": "${deps.topics.filter(n, n != 'audit').join(',')}",
                "orders": "${string(deps.topics.exists(n, n == 'orders'))}",
                "host": "${deps.topics[resource.metadata.name].outputs.host}",
            })),
            per_topic(
                "${each.name}",
                json!({"host": "${each.outputs.host}", "key": "${each['outputs'].host}"}),
            ),
        ];
        for manifests in accepted {
            let data = manifests[0]["template"]["data"].clone();
            assert_eq!(leaks(manifests), None, "{data}");
        }
    }

    #[test]
    fn a_condition_that_reads_a_secret_output_is_refused() {
        let with = |expr: &str| {
            let mut spec = consumer(config(json!({})));
            spec.conditions = BTreeMap::from([("Late".to_owned(), expr.to_owned())]);
            check_contracts(&spec, toy)
        };
        for expr in [
            "${deps.db.outputs.password}",
            "${deps.db.outputs['password']}",
            "${deps.db.outputs[resource.metadata.name]}",
            "${string(deps.db)}",
            "${string(deps.db.outputs)}",
            "${[deps.db][0].outputs.password}",
            "${string(deps)}",
            "${deps.topics[resource.metadata.name].outputs.password}",
        ] {
            let r = with(expr).expect_err(expr);
            assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET, "{expr}: {r}");
            assert!(
                r.message
                    .starts_with("condition \"Late\" reads a secret value, read from the output"),
                "{expr}: {r}"
            );
            assert_eq!(r.at, crate::path::at!["conditions", "Late"], "{expr}");
        }
        for expr in [
            "${deps.db.outputs.host}",
            "${deps.topics[resource.metadata.name].outputs.host}",
            "${string(size(deps.topics))}",
        ] {
            assert_eq!(with(expr).err(), None, "{expr}");
        }
        let r = with("${deps.db.outputs.port}").expect_err("no such key");
        assert_eq!(r.reason, reason::UNKNOWN_OUTPUT, "{r}");
    }

    #[test]
    fn a_for_each_key_that_reads_a_secret_output_is_refused() {
        for key in [
            "${each.outputs.password}",
            "${each.name}-${each.outputs.password}",
            "${each[resource.metadata.name].password}",
        ] {
            let r = leaks(per_topic(key, json!({}))).expect("a secret key");
            assert_eq!(r.reason, reason::SECRET_OUTSIDE_SECRET, "{key}: {r}");
            assert!(
                r.message.contains(
                    "manifest \"topics\" key reads a secret value, read from the output \"password\" of the slot \"topics\""
                ),
                "{key}: {r}"
            );
            assert_eq!(r.at, crate::path::at!["manifests", 0, "key"]);
        }
        let host = per_topic("${each.outputs.host}", json!({}));
        assert_eq!(leaks(host), None);
    }

    fn requires() -> BTreeMap<String, Slot> {
        serde_json::from_value(json!({
            "db": {"contract": "postgresql/v1"},
            "cache": {"contract": "redis/v1", "optional": true},
            "topics": {"contract": "kafka-topic/v1", "multiple": true},
        }))
        .expect("slots")
    }

    #[test]
    fn an_instance_fills_slots_by_ref_and_a_list_slot_with_a_map_of_named_entries() {
        let instance = json!({"metadata": {"name": "shop"}, "spec": {"dependencies": {
            "db": {"ref": {"kind": "Postgres", "name": "orders-db"}},
            "topics": {
                "orders": {"ref": {"kind": "Topic", "name": "orders"}},
                "audit": {"ref": {"kind": "Topic", "name": "audit-log"}},
                "kindless": {"ref": {"name": "x"}},
            },
            "other": {"ref": {"kind": "X", "name": "y"}},
        }}});
        let found = entries(&requires(), &instance);
        let named: Vec<_> = found
            .iter()
            .map(|e| (e.place(), e.kind.as_str(), e.name.as_str()))
            .collect();
        assert_eq!(
            named,
            [
                ("slot \"db\"".to_owned(), "Postgres", "orders-db"),
                (
                    "slot \"topics\" entry \"audit\"".to_owned(),
                    "Topic",
                    "audit-log"
                ),
                (
                    "slot \"topics\" entry \"orders\"".to_owned(),
                    "Topic",
                    "orders"
                ),
            ]
        );
        assert!(unfilled(&requires(), &found).is_empty());
        assert_eq!(unfilled(&requires(), &found[1..]), ["db"]);
    }

    #[test]
    fn deps_hold_each_slot_and_a_list_slot_by_entry_name() {
        let slots = requires();
        let instance = json!({"spec": {"dependencies": {
            "db": {"ref": {"kind": "Postgres", "name": "orders-db"}},
            "topics": {"orders": {"ref": {"kind": "Topic", "name": "orders"}}},
        }}});
        let found = entries(&slots, &instance);
        let given: Vec<_> = found
            .into_iter()
            .map(|e| {
                let filled = Filled {
                    outputs: Some(BTreeMap::from([("host".to_owned(), e.name.clone())])),
                    binding_secret: format!("{}-binding", e.name),
                };
                (e, filled)
            })
            .collect();
        assert_eq!(
            value(&slots, &given),
            json!({
                "db": {"bindingSecret": "orders-db-binding", "outputs": {"host": "orders-db"}},
                "topics": {"orders": {"name": "orders", "bindingSecret": "orders-binding", "outputs": {"host": "orders"}}},
            })
        );
    }

    #[test]
    fn without_slots_the_schema_has_no_empty_properties() {
        assert_eq!(
            schema(&BTreeMap::new()),
            json!({"type": "object", "description": "The resources this one uses, by slot."})
        );
    }

    #[test]
    fn the_schema_has_a_field_per_slot_and_a_map_for_a_list_slot() {
        let schema = schema(&requires());
        let db = &schema["properties"]["db"];
        assert_eq!(db["type"], "object");
        assert_eq!(db["required"], json!(["ref"]));
        assert_eq!(db["properties"]["ref"]["required"], json!(["kind", "name"]));
        let fields: Vec<&String> = db["properties"]
            .as_object()
            .map(|p| p.keys().collect())
            .unwrap_or_default();
        assert_eq!(fields, ["mount", "ref"]);
        let topics = &schema["properties"]["topics"];
        assert_eq!(topics["type"], "object");
        assert_eq!(topics["additionalProperties"]["required"], json!(["ref"]));
        assert!(
            topics["x-kubernetes-validations"][0]["rule"]
                .as_str()
                .is_some_and(|r| r.contains("self.all(k")),
            "{topics}"
        );
    }

    /// A template whose slot `*` takes any resources, with these
    /// manifests.
    fn any(manifests: Value) -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "App", "plural": "apps", "version": "v1"},
            "templateVersion": "1.0.0",
            "requires": {"*": {}},
            "manifests": manifests,
        }))
        .expect("a template")
    }

    #[test]
    fn the_slot_any_takes_resources_of_any_name_and_contract() {
        let slots = any(json!([])).requires;
        let instance = json!({"metadata": {"name": "shop"}, "spec": {"dependencies": {
            "db": {"ref": {"kind": "Postgres", "name": "orders-db"}},
            "upstream": {"ref": {"kind": "WebApp", "name": "pricing", "namespace": "other"}},
            "Bad-Name": {"ref": {"kind": "X", "name": "y"}},
            "kindless": {"ref": {"name": "x"}},
        }}});
        let found = entries(&slots, &instance);
        let named: Vec<_> = found
            .iter()
            .map(|e| {
                (
                    e.place(),
                    e.kind.as_str(),
                    e.name.as_str(),
                    e.namespace.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            named,
            [
                ("slot \"db\"".to_owned(), "Postgres", "orders-db", None),
                (
                    "slot \"upstream\"".to_owned(),
                    "WebApp",
                    "pricing",
                    Some("other")
                ),
            ]
        );
        assert!(unfilled(&slots, &[]).is_empty(), "none is required");
        assert_eq!(declared(&slots, "db"), slots.get("*"));
        let given: Vec<_> = found
            .into_iter()
            .map(|e| {
                let filled = Filled {
                    outputs: Some(BTreeMap::from([("host".to_owned(), e.name.clone())])),
                    binding_secret: format!("{}-binding", e.name),
                };
                (e, filled)
            })
            .collect();
        assert_eq!(
            value(&slots, &given),
            json!({
                "db": {"bindingSecret": "orders-db-binding", "outputs": {"host": "orders-db"}},
                "upstream": {"bindingSecret": "pricing-binding", "outputs": {"host": "pricing"}},
            })
        );
        let schema = schema(&slots);
        assert!(schema.get("properties").is_none());
        assert_eq!(schema["additionalProperties"]["required"], json!(["ref"]));
        assert_eq!(schema["maxProperties"], 50);
    }

    #[test]
    fn expressions_read_a_resource_of_the_slot_any_by_its_name_and_its_outputs_are_secret() {
        let mounts = config(json!({
            "names": "${deps.map(n, n).join(',')}",
            "bindings": "${deps.map(n, deps[n].bindingSecret).join(',')}",
            "db": "${string(has(deps.db))}",
        }));
        let spec = any(mounts);
        check(&spec).expect("accepted");
        check_contracts(&spec, toy).expect("no contract to check");
        let renderer = Renderer::new(&spec).expect("a renderer");
        let deps = json!({
            "db": {"bindingSecret": "orders-db-toy-binding", "outputs": {"host": "orders-db"}},
            "upstream": {"bindingSecret": "pricing-binding", "outputs": {"host": "pricing"}},
        });
        let plan = renderer.render(&shop(), &deps, &BTreeMap::new());
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        assert_eq!(
            plan.objects[0].object["data"],
            json!({"names": "db,upstream", "bindings": "orders-db-toy-binding,pricing-binding", "db": "true"})
        );
        // Without a contract, any output may be secret.
        let leaked = any(config(json!({"host": "${deps.db.outputs.host}"})));
        assert_eq!(
            check_contracts(&leaked, toy)
                .expect_err("may be secret")
                .reason,
            reason::SECRET_OUTSIDE_SECRET
        );
    }

    #[test]
    fn the_slot_any_is_the_only_slot_no_list_and_only_it_may_leave_out_its_contract() {
        let mut shared = any(json!([]));
        shared.requires.insert(
            "db".into(),
            serde_json::from_value(json!({"contract": "toy/v1"})).expect("a slot"),
        );
        let refused = check(&shared).expect_err("* and db");
        assert_eq!(refused.reason, reason::INVALID_SLOT);
        assert!(refused.message.contains("the only slot"), "{refused}");
        let mut list = any(json!([]));
        list.requires.get_mut("*").expect("*").multiple = true;
        assert_eq!(
            check(&list).expect_err("a list").reason,
            reason::INVALID_SLOT
        );
        let mut bare = consumer(json!([]));
        bare.requires.get_mut("db").expect("db").contract = None;
        let refused = check(&bare).expect_err("no contract");
        assert!(refused.message.contains("only the slot *"), "{refused}");
        let mut restricted = any(json!([]));
        restricted.requires.get_mut("*").expect("*").contract = Some("toy/v1".into());
        check(&restricted).expect("a contract for every resource");
        check_contracts(&restricted, toy).expect("the contract exists");
    }
}
