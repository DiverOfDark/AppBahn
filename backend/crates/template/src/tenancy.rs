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

use appbahn_api::{ContractRef, ResourceTemplateSpec};
use serde_json::Value;

use crate::path::{FieldPath, at};
use crate::rejection::{Rejection, reason};
use crate::render::{Problem, Renderer, Secrets};
pub use crate::tenant::CLAIM;
use crate::tenant::{check_shape, spec, value_id, within};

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
    use serde_json::json;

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
