//! Tenancy: what each claim on an instance of a template with a `tenancy`
//! renders. A claim is one consumer's tenant of the instance, for a
//! consumer in another namespace. Its manifests render once per claim, in
//! the instance's namespace, and read the claim as `claim`, the instance's
//! parameters and the instance as `params` and `resource`, and the
//! instance's own objects by their ids. Its outputs, once its `readyWhen`
//! holds, are the consumer's.
//!
//! An aggregated list is a list in one of the instance's own objects that
//! holds an entry per claim, such as CloudNativePG's `spec.managed.roles`:
//! the instance renders it from all its claims, after the entries its own
//! manifest gives, sorted by key, so claims never write to it themselves.
//! The entry of a claim being deleted gets the operator's marker for
//! removal, `absent`, and leaves the list once `gone` holds.
//!
//! A tenancy renders with a [`Renderer`] of a template of its own: the
//! instance's manifests, read and never rendered, the claim as one more,
//! the tenancy's manifests, and one per entry and `gone` holding its value.
//! So it is checked, and its secret values traced, as any template is.

use std::collections::BTreeMap;

use appbahn_api::{ContractRef, Manifest, ResourceTemplateSpec};
use serde_json::{Value, json};

use crate::check::{Rejection, expressions, reason};
use crate::path::{FieldPath, Step, at};
use crate::render::{Problem, Renderer, Secrets};

/// The variable a tenancy's expressions read the claim from.
pub const CLAIM: &str = "claim";

/// The prefix of the ids of the manifests that hold an entry's value or a
/// `gone` expression; no manifest of a tenancy may take it.
const VALUE_PREFIX: &str = "tenancyValue";

/// The apiVersion of the manifests a tenancy's template reads and never
/// renders: the claim, and each value.
const OWN_API_VERSION: &str = "appbahn.cloud/v1alpha1";

/// A template's tenancy, checked and compiled.
pub struct Tenancy {
    renderer: Renderer,
    ids: Vec<String>,
    aggregates: Vec<Aggregated>,
    contract: ContractRef,
}

/// One aggregated list, compiled.
#[derive(Clone, Debug)]
pub struct Aggregated {
    /// The id of the instance's manifest whose object holds the list.
    pub manifest: String,
    /// The list's path in that object.
    pub field: FieldPath,
    /// The field that tells entries apart.
    pub key: String,
    absent: Option<Value>,
    entry: String,
    gone: Option<String>,
}

/// The id of the manifest that holds the value of aggregate `i`'s entry, or
/// of its `gone`.
fn value_id(i: usize, gone: bool) -> String {
    format!("{VALUE_PREFIX}{i}{}", if gone { "Gone" } else { "Entry" })
}

/// A manifest of the tenancy's template that only holds a value.
fn holding(id: String, value: Value) -> Manifest {
    Manifest {
        id,
        template: json!({
            "apiVersion": OWN_API_VERSION,
            "kind": "TenancyValue",
            "metadata": {"name": "value"},
            "value": value,
        }),
        yields: Vec::new(),
        for_each: None,
        key: None,
        include_when: None,
        inline_secrets: Vec::new(),
    }
}

/// The template a tenancy renders with, or `None` for a template without
/// one: the instance's manifests, the claim, the tenancy's manifests, and a
/// manifest per entry and `gone`; the tenancy's `readyWhen` and outputs,
/// providing its contract.
pub fn spec(template: &ResourceTemplateSpec) -> Option<ResourceTemplateSpec> {
    let tenancy = template.tenancy.as_ref()?;
    let mut manifests = template.manifests.clone();
    manifests.push(Manifest {
        id: CLAIM.to_owned(),
        template: json!({
            "apiVersion": OWN_API_VERSION,
            "kind": "ResourceClaim",
            "metadata": {"name": CLAIM},
        }),
        yields: Vec::new(),
        for_each: None,
        key: None,
        include_when: None,
        inline_secrets: Vec::new(),
    });
    manifests.extend(tenancy.manifests.iter().cloned());
    for (i, aggregate) in tenancy.aggregate.iter().enumerate() {
        manifests.push(holding(value_id(i, false), aggregate.entry.clone()));
        if let Some(gone) = &aggregate.gone {
            manifests.push(holding(value_id(i, true), json!(gone)));
        }
    }
    Some(ResourceTemplateSpec {
        manifests,
        ready_when: tenancy.ready_when.clone(),
        outputs: tenancy.outputs.clone(),
        outputs_from: None,
        provides: vec![tenancy.contract.clone()],
        tenancy: None,
        ..template.clone()
    })
}

/// Where a fault of the tenancy's template is in the template: a path
/// into the tenancy's template, mapped back.
fn place(template: &ResourceTemplateSpec, at: &[Step]) -> Vec<Step> {
    let Some(tenancy) = &template.tenancy else {
        return at.to_vec();
    };
    let own = template.manifests.len();
    match at {
        [Step::Key(m), Step::Index(i), rest @ ..] if m == "manifests" => {
            let i = *i;
            if i < own {
                return at.to_vec();
            }
            if i == own {
                return at!["tenancy"];
            }
            let j = i - own - 1;
            if j < tenancy.manifests.len() {
                let mut path = at!["tenancy", "manifests", j];
                path.extend(rest.iter().cloned());
                return path;
            }
            let mut k = j - tenancy.manifests.len();
            for (a, aggregate) in tenancy.aggregate.iter().enumerate() {
                if k == 0 {
                    let mut path = at!["tenancy", "aggregate", a, "entry"];
                    path.extend(rest.iter().skip(2).cloned());
                    return path;
                }
                k -= 1;
                if aggregate.gone.is_some() {
                    if k == 0 {
                        return at!["tenancy", "aggregate", a, "gone"];
                    }
                    k -= 1;
                }
            }
            at!["tenancy"]
        }
        [Step::Key(f), ..] if f == "provides" => at!["tenancy", "contract"],
        _ => {
            let mut path = at!["tenancy"];
            path.extend(at.iter().cloned());
            path
        }
    }
}

/// The same rejection, about the tenancy: its message says so, without the
/// ids of the manifests that hold values, and its path is in the template.
pub fn within(template: &ResourceTemplateSpec, rejection: Rejection) -> Rejection {
    let mut message = format!("tenancy: {}", rejection.message);
    if let Some(tenancy) = &template.tenancy {
        for i in 0..tenancy.aggregate.len() {
            message = message
                .replace(
                    &format!("manifest {:?}", value_id(i, false)),
                    &format!("aggregate[{i}].entry"),
                )
                .replace(
                    &format!("manifest {:?}", value_id(i, true)),
                    &format!("aggregate[{i}].gone"),
                );
        }
    }
    let at = place(template, &rejection.at);
    Rejection {
        message,
        at,
        ..rejection
    }
}

/// Checks what the tenancy's template does not: its contract, its
/// manifests' ids, and each aggregated list's manifest, field, key and
/// entry.
fn check_shape(template: &ResourceTemplateSpec) -> Result<(), Rejection> {
    let Some(tenancy) = &template.tenancy else {
        return Ok(());
    };
    ContractRef::parse(&tenancy.contract).map_err(|m| {
        Rejection::new(reason::INVALID_CONTRACT, format!("tenancy: {m}"))
            .at(at!["tenancy", "contract"])
    })?;
    let own: Vec<&str> = template.manifests.iter().map(|m| m.id.as_str()).collect();
    let invalid = |at: Vec<Step>, m: String| {
        Err(Rejection::new(reason::INVALID_MANIFEST, format!("tenancy: {m}")).at(at))
    };
    if own.contains(&CLAIM) {
        return invalid(
            at!["manifests"],
            format!(
                "a manifest of a template with a tenancy may not have the id {CLAIM:?}, which tenancy expressions read the claim from"
            ),
        );
    }
    for (j, manifest) in tenancy.manifests.iter().enumerate() {
        let id = manifest.id.as_str();
        if id == CLAIM || own.contains(&id) || id.starts_with(VALUE_PREFIX) {
            return invalid(
                at!["tenancy", "manifests", j, "id"],
                format!(
                    "manifests[{j}].id {id:?} is taken: by the claim, by a manifest of the template, or by the prefix {VALUE_PREFIX}"
                ),
            );
        }
        if manifest.for_each.is_some() {
            return invalid(
                at!["tenancy", "manifests", j, "forEach"],
                format!("manifest {id:?} has forEach; a tenancy renders one object per manifest"),
            );
        }
    }
    for (i, aggregate) in tenancy.aggregate.iter().enumerate() {
        let invalid = |field: &str, m: String| {
            Err(Rejection::new(
                reason::INVALID_MANIFEST,
                format!("tenancy: aggregate[{i}] {m}"),
            )
            .at(at!["tenancy", "aggregate", i, field]))
        };
        match template
            .manifests
            .iter()
            .find(|m| m.id == aggregate.manifest)
        {
            None => {
                return invalid(
                    "manifest",
                    format!(
                        "names the manifest {:?}, which the template does not have",
                        aggregate.manifest
                    ),
                );
            }
            Some(m) if m.for_each.is_some() => {
                return invalid(
                    "manifest",
                    format!(
                        "names the manifest {:?}, which has forEach; a list is aggregated into one object",
                        aggregate.manifest
                    ),
                );
            }
            Some(_) => {}
        }
        if let Err(m) = FieldPath::parse(&aggregate.field) {
            return invalid("field", m);
        }
        if aggregate.key.is_empty() || aggregate.key.contains("${") {
            return invalid(
                "key",
                "has no key: the name of the field that tells entries apart".to_owned(),
            );
        }
        if !aggregate.entry.is_object() {
            return invalid("entry", "has no object as its entry".to_owned());
        }
        if aggregate.absent.as_ref().is_some_and(|a| !a.is_object()) {
            return invalid(
                "absent",
                "has an absent marker that is not an object".to_owned(),
            );
        }
        if let Some(gone) = &aggregate.gone {
            let one = expressions(gone).is_ok_and(|e| {
                e.len() == 1 && gone.trim().starts_with("${") && gone.trim().ends_with('}')
            });
            if !one {
                return invalid(
                    "gone",
                    "is not one expression, ${…}, that gives a bool".to_owned(),
                );
            }
        }
    }
    Ok(())
}

/// Checks a template's tenancy, if it has one.
pub(crate) fn check(template: &ResourceTemplateSpec) -> Result<(), Rejection> {
    check_shape(template)?;
    let Some(spec) = spec(template) else {
        return Ok(());
    };
    crate::check::check(&spec).map_err(|r| within(template, r))?;
    let reads = crate::check::reads(&spec).map_err(|r| within(template, r))?;
    for (i, _) in template
        .tenancy
        .iter()
        .flat_map(|t| &t.aggregate)
        .enumerate()
    {
        let id = value_id(i, false);
        let index = spec.manifests.iter().position(|m| m.id == id);
        let other = index
            .and_then(|i| reads.get(i))
            .and_then(|r| r.iter().find(|r| r.as_str() != CLAIM));
        if let Some(other) = other {
            return Err(Rejection::new(
                reason::UNKNOWN_MANIFEST,
                format!(
                    "tenancy: aggregate[{i}].entry reads {other:?}; an entry reads only claim, params and resource, as it is rendered into the instance's own object"
                ),
            )
            .at(at!["tenancy", "aggregate", i, "entry"]));
        }
    }
    Ok(())
}

impl Tenancy {
    /// The template's tenancy, compiled, or `None` when it has none.
    pub fn new(template: &ResourceTemplateSpec) -> Result<Option<Tenancy>, Rejection> {
        let Some(tenancy) = &template.tenancy else {
            return Ok(None);
        };
        check_shape(template)?;
        let spec = spec(template).unwrap_or_else(|| template.clone());
        let renderer = Renderer::new(&spec).map_err(|r| within(template, r))?;
        let ids: Vec<String> = renderer
            .ids()
            .filter(|id| tenancy.manifests.iter().any(|m| m.id == *id))
            .map(str::to_owned)
            .collect();
        let aggregates = tenancy
            .aggregate
            .iter()
            .enumerate()
            .map(|(i, a)| Aggregated {
                manifest: a.manifest.clone(),
                field: FieldPath::parse(&a.field).unwrap_or_else(|_| FieldPath::of(&[])),
                key: a.key.clone(),
                absent: a.absent.clone(),
                entry: value_id(i, false),
                gone: a.gone.as_ref().map(|_| value_id(i, true)),
            })
            .collect();
        let contract = ContractRef::parse(&tenancy.contract).map_err(|m| {
            Rejection::new(reason::INVALID_CONTRACT, m).at(at!["tenancy", "contract"])
        })?;
        Ok(Some(Tenancy {
            renderer,
            ids,
            aggregates,
            contract,
        }))
    }

    /// The renderer of the tenancy's manifests, readiness and outputs. Its
    /// expressions read the claim from `observed` under [`CLAIM`], and the
    /// instance's objects by their ids.
    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// The ids of the tenancy's manifests, in the order to apply them.
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// The contract each consumer gets.
    pub fn contract(&self) -> &ContractRef {
        &self.contract
    }

    /// The aggregated lists.
    pub fn aggregates(&self) -> &[Aggregated] {
        &self.aggregates
    }

    /// The entry of `claim`, as JSON, in the list `aggregate`: with the
    /// marker for removal merged over it when `removing`.
    pub fn entry(
        &self,
        aggregate: &Aggregated,
        instance: &Value,
        deps: &Value,
        claim: &Value,
        removing: bool,
    ) -> Result<Value, Problem> {
        let observed = BTreeMap::from([(CLAIM.to_owned(), claim.clone())]);
        let rendered = self.renderer.render_manifest_with(
            &aggregate.entry,
            instance,
            deps,
            &observed,
            &Secrets::new(),
        )?;
        let mut entry = rendered
            .into_iter()
            .next()
            .map(|r| r.object["value"].clone())
            .unwrap_or_default();
        if removing && let Some(absent) = &aggregate.absent {
            json_patch::merge(&mut entry, absent);
        }
        Ok(entry)
    }

    /// Whether the operator reports the removed entry of a claim gone from
    /// the list `aggregate`, by its `gone`, over `observed`: the instance's
    /// objects and the claim. Without a `gone` it is gone at once.
    pub fn gone(
        &self,
        aggregate: &Aggregated,
        instance: &Value,
        deps: &Value,
        observed: &BTreeMap<String, Value>,
    ) -> Result<bool, Problem> {
        let Some(id) = &aggregate.gone else {
            return Ok(true);
        };
        let rendered =
            self.renderer
                .render_manifest_with(id, instance, deps, observed, &Secrets::new())?;
        match rendered.first().map(|r| &r.object["value"]) {
            Some(Value::Bool(gone)) => Ok(*gone),
            _ => Err(Problem::Failed {
                place: "gone".to_owned(),
                message: "did not give a bool".to_owned(),
            }),
        }
    }
}

/// Sets the aggregated list at `field` of `object`: the entries the object
/// already holds there, as its own manifest rendered them, except those
/// with the key of an entry of `entries`, then `entries`, sorted by `key`.
pub fn aggregate(object: &mut Value, field: &FieldPath, key: &str, mut entries: Vec<Value>) {
    let text = |e: &Value| match &e[key] {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    entries.sort_by_key(text);
    let keys: Vec<String> = entries.iter().map(text).collect();
    let mut list: Vec<Value> = field
        .get(object)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| !keys.contains(&text(e)))
        .collect();
    if list.is_empty() && entries.is_empty() {
        return;
    }
    list.extend(entries);
    field.set(object, Value::Array(list));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::check;

    /// A template with a ConfigMap `server` that holds a list `users`, and
    /// this tenancy.
    fn template(tenancy: Value) -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Shared", "plural": "shareds", "version": "v1"},
            "templateVersion": "1.0.0",
            "manifests": [{"id": "server", "template": {
                "apiVersion": "example.com/v1", "kind": "Server",
                "metadata": {"name": "${resource.metadata.name}"},
                "spec": {"users": [{"name": "admin"}]},
            }}],
            "provides": ["toy/v1"],
            "outputs": {"host": "${server.metadata.name}"},
            "tenancy": tenancy,
        }))
        .expect("a template")
    }

    fn tenancy() -> Value {
        json!({
            "contract": "toy/v1",
            "manifests": [{"id": "tenant", "template": {
                "apiVersion": "example.com/v1", "kind": "Tenant",
                "metadata": {"name": "${claim.metadata.name}"},
                "spec": {"server": "${server.metadata.name}"},
            }}],
            "aggregate": [{
                "manifest": "server",
                "field": "spec.users",
                "key": "name",
                "entry": {"name": "${claim.metadata.name}", "login": true},
                "absent": {"ensure": "absent", "login": null},
                "gone": "${claim.metadata.name in server.?status.?gone.orValue([]) && !(claim.metadata.name in server.?status.?failed.orValue({}))}",
            }],
            "readyWhen": "${has(tenant.status.ready) && tenant.status.ready}",
            "outputs": {
                "host": "${server.metadata.name}",
                "username": "${claim.metadata.name}",
                "password": "${secret(claim.metadata.name + '-credentials').password}",
            },
        })
    }

    #[test]
    fn a_tenancy_renders_per_claim_with_the_instances_objects() {
        let spec = template(tenancy());
        check(&spec).expect("accepted");
        let tenancy = Tenancy::new(&spec).expect("compiles").expect("a tenancy");
        assert_eq!(tenancy.ids(), ["tenant"]);
        assert_eq!(tenancy.contract().to_string(), "toy/v1");
        let instance = json!({"metadata": {"name": "pg", "namespace": "data"}, "spec": {}});
        let claim = json!({"metadata": {"name": "shop-api-db", "namespace": "data"}});
        let observed = BTreeMap::from([
            (
                "server".to_owned(),
                json!({"metadata": {"name": "pg"}, "status": {"gone": ["old"]}}),
            ),
            (CLAIM.to_owned(), claim.clone()),
        ]);
        let objects = tenancy
            .renderer()
            .render_manifest_with(
                "tenant",
                &instance,
                &Value::Null,
                &observed,
                &Secrets::new(),
            )
            .expect("rendered");
        assert_eq!(objects[0].object["metadata"]["name"], "shop-api-db");
        assert_eq!(objects[0].object["spec"]["server"], "pg");

        let aggregated = &tenancy.aggregates()[0];
        let entry = tenancy
            .entry(aggregated, &instance, &Value::Null, &claim, false)
            .expect("an entry");
        assert_eq!(entry, json!({"name": "shop-api-db", "login": true}));
        let removing = tenancy
            .entry(aggregated, &instance, &Value::Null, &claim, true)
            .expect("an entry");
        assert_eq!(removing, json!({"name": "shop-api-db", "ensure": "absent"}));
        assert!(
            !tenancy
                .gone(aggregated, &instance, &Value::Null, &observed)
                .expect("gone")
        );
        let mut fresh = observed.clone();
        fresh.insert("server".to_owned(), json!({"metadata": {"name": "pg"}}));
        assert!(
            !tenancy
                .gone(aggregated, &instance, &Value::Null, &fresh)
                .expect("gone")
        );
        let mut done = observed.clone();
        done.insert(
            "server".to_owned(),
            json!({"metadata": {"name": "pg"}, "status": {"gone": ["shop-api-db"]}}),
        );
        assert!(
            tenancy
                .gone(aggregated, &instance, &Value::Null, &done)
                .expect("gone")
        );
    }

    #[test]
    fn an_aggregated_list_keeps_the_objects_own_entries_then_the_claims_sorted() {
        let mut object = json!({"spec": {"users": [{"name": "admin"}, {"name": "b"}]}});
        let field = FieldPath::parse("spec.users").expect("a path");
        aggregate(
            &mut object,
            &field,
            "name",
            vec![
                json!({"name": "c"}),
                json!({"name": "b", "ensure": "absent"}),
            ],
        );
        assert_eq!(
            object["spec"]["users"],
            json!([{"name": "admin"}, {"name": "b", "ensure": "absent"}, {"name": "c"}])
        );
        let mut untouched = json!({"spec": {}});
        aggregate(&mut untouched, &field, "name", Vec::new());
        assert_eq!(untouched, json!({"spec": {}}));
    }

    #[test]
    fn a_faulty_tenancy_is_refused_where_it_is() {
        let mut entry_reads_server = tenancy();
        entry_reads_server["aggregate"][0]["entry"]["host"] = json!("${server.metadata.name}");
        let refused = check(&template(entry_reads_server)).expect_err("refused");
        assert!(
            refused
                .message
                .contains("aggregate[0].entry reads \"server\""),
            "{refused}"
        );
        assert_eq!(refused.at, at!["tenancy", "aggregate", 0, "entry"]);

        let mut unknown = tenancy();
        unknown["manifests"][0]["template"]["spec"]["server"] = json!("${nothing.metadata.name}");
        let refused = check(&template(unknown)).expect_err("refused");
        assert_eq!(refused.reason, reason::UNKNOWN_MANIFEST);
        assert!(refused.message.starts_with("tenancy: "), "{refused}");
        assert_eq!(
            refused.at,
            at!["tenancy", "manifests", 0, "template", "spec", "server"]
        );

        let mut no_manifest = tenancy();
        no_manifest["aggregate"][0]["manifest"] = json!("db");
        let refused = check(&template(no_manifest)).expect_err("refused");
        assert_eq!(refused.at, at!["tenancy", "aggregate", 0, "manifest"]);

        let mut leaks = tenancy();
        leaks["manifests"][0]["template"]["spec"]["password"] =
            json!("${secret(claim.metadata.name + '-credentials').password}");
        let refused = check(&template(leaks)).expect_err("refused");
        assert_eq!(refused.reason, reason::SECRET_OUTSIDE_SECRET);
        assert_eq!(
            refused.at,
            at!["tenancy", "manifests", 0, "template", "spec", "password"]
        );

        let mut taken = tenancy();
        taken["manifests"][0]["id"] = json!("server");
        assert_eq!(
            check(&template(taken)).expect_err("refused").reason,
            reason::INVALID_MANIFEST
        );
    }
}
