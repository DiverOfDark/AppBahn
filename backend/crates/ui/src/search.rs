//! What the command palette searches: the templates and the instances one
//! person may see, from the shared cache. The palette fetches it when it
//! opens and filters it as the person types.

use std::collections::BTreeSet;
use std::sync::Arc;

use appbahn_api::ResourceTemplate;
use kube::ResourceExt;
use kube::api::DynamicObject;
use serde::Serialize;
use utoipa::ToSchema;

use crate::access::Question;
use crate::instances;
use crate::status::State;

/// Everything the palette may find for the person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Search {
    /// The templates, when the person may list them.
    pub templates: Vec<SearchTemplate>,
    /// The permission the person lacks to see templates, such as
    /// `list resourcetemplates.appbahn.cloud`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub templates_denied: Option<String>,
    /// The instances of every kind the person may list, in each namespace
    /// where they may, sorted by namespace, kind and name.
    pub instances: Vec<SearchInstance>,
}

/// A template the palette finds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchTemplate {
    pub name: String,
    /// The kind it generates.
    pub kind: String,
    /// The generated kind's group.
    pub group: String,
}

/// An instance the palette finds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchInstance {
    pub name: String,
    pub namespace: String,
    pub kind: String,
    /// The kind's CRD name, `<plural>.<group>`.
    pub crd: String,
    /// The template the kind comes from.
    pub template: String,
    pub state: State,
}

/// The templates as the palette lists them.
pub fn templates<'a>(all: impl IntoIterator<Item = &'a ResourceTemplate>) -> Vec<SearchTemplate> {
    all.into_iter()
        .map(|t| SearchTemplate {
            name: t.name_any(),
            kind: t.spec.crd.kind.clone(),
            group: t.spec.crd.group.clone(),
        })
        .collect()
}

/// The namespaces that hold instances, sorted: those whose question to ask
/// when the person may not list the kind in every namespace.
pub fn namespaces(objects: &[Arc<DynamicObject>]) -> BTreeSet<String> {
    objects.iter().filter_map(|o| o.namespace()).collect()
}

/// The question that decides whether the person sees a kind's instances in
/// every namespace at once.
pub fn everywhere(crd: &str) -> Question {
    instances::question(crd, "")
}

/// The instances of the kind generated as `crd` in the namespaces the
/// person may list it in: all of them when `everywhere`, else those of
/// `namespaces`.
pub fn instances(
    crd: &str,
    template: Option<&ResourceTemplate>,
    objects: &[Arc<DynamicObject>],
    everywhere: bool,
    namespaces: &BTreeSet<String>,
) -> Vec<SearchInstance> {
    objects
        .iter()
        .filter_map(|o| {
            let namespace = o.namespace()?;
            if !everywhere && !namespaces.contains(&namespace) {
                return None;
            }
            let kind = o
                .types
                .as_ref()
                .map(|t| t.kind.clone())
                .or_else(|| template.map(|t| t.spec.crd.kind.clone()))
                .unwrap_or_default();
            let from = o.data["status"]["template"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| template.map(ResourceExt::name_any))
                .unwrap_or_default();
            Some(SearchInstance {
                name: o.name_any(),
                namespace,
                kind,
                crd: crd.to_owned(),
                template: from,
                state: instances::state(o),
            })
        })
        .collect()
}

/// Sorts the instances by namespace, kind and name.
pub fn sort(instances: &mut [SearchInstance]) {
    instances
        .sort_by(|a, b| (&a.namespace, &a.kind, &a.name).cmp(&(&b.namespace, &b.kind, &b.name)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn object(namespace: &str, name: &str, status: serde_json::Value) -> Arc<DynamicObject> {
        Arc::new(
            serde_json::from_value(json!({
                "apiVersion": "templates.example.com/v1", "kind": "Store",
                "metadata": {"name": name, "namespace": namespace, "generation": 1},
                "spec": {},
                "status": status,
            }))
            .expect("an object"),
        )
    }

    #[test]
    fn only_the_namespaces_allowed_and_each_instance_s_state() {
        let ready = json!({"observedGeneration": 1, "template": "store", "conditions": [
            {"type": "Rendered", "status": "True", "reason": "Rendered"},
            {"type": "Ready", "status": "True", "reason": "Ready"},
        ]});
        let objects = [
            object("shop", "db", ready),
            object("billing", "db", json!({})),
        ];
        assert_eq!(
            namespaces(&objects).into_iter().collect::<Vec<_>>(),
            ["billing", "shop"]
        );
        let shop = BTreeSet::from(["shop".to_owned()]);
        let found = instances("stores.templates.example.com", None, &objects, false, &shop);
        assert_eq!(
            found,
            [SearchInstance {
                name: "db".into(),
                namespace: "shop".into(),
                kind: "Store".into(),
                crd: "stores.templates.example.com".into(),
                template: "store".into(),
                state: State::Ready,
            }]
        );
        let mut all = instances(
            "stores.templates.example.com",
            None,
            &objects,
            true,
            &BTreeSet::new(),
        );
        sort(&mut all);
        let at: Vec<(&str, State)> = all
            .iter()
            .map(|i| (i.namespace.as_str(), i.state))
            .collect();
        assert_eq!(at, [("billing", State::Pending), ("shop", State::Ready)]);
    }
}
