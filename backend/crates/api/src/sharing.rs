//! The [`ResourceGrant`] and [`ResourceClaim`] kinds: a resource shared
//! with other namespaces, and one tenant of it.

use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::RenderedObject;

/// The finalizer on a [`ResourceClaim`]: deleting it waits until its
/// tenant is removed from the shared resource.
pub const TENANT_FINALIZER: &str = "appbahn.cloud/tenant";

/// A resource of a generated kind, by its kind and name.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct ResourceRef {
    /// Its kind, such as `Postgres`.
    pub kind: String,
    /// Its name.
    pub name: String,
}

/// Lets other namespaces use a resource of this namespace: a slot of an
/// instance in a namespace the grant matches may `ref` it, and gets its own
/// tenant of it, through a [`ResourceClaim`]. Only the instances of a
/// template with a `tenancy` can be granted.
#[derive(CustomResource, Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[kube(
    group = "appbahn.cloud",
    version = "v1alpha1",
    kind = "ResourceGrant",
    namespaced,
    printcolumn = r#"{"name": "Kind", "type": "string", "jsonPath": ".spec.resource.kind"}"#,
    printcolumn = r#"{"name": "Resource", "type": "string", "jsonPath": ".spec.resource.name"}"#,
    printcolumn = r#"{"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"}"#
)]
pub struct ResourceGrantSpec {
    /// The resource granted, in the grant's namespace.
    pub resource: ResourceRef,
    /// The namespaces it is granted to: each entry names one, or selects
    /// them by their labels.
    pub to: Vec<GrantTarget>,
}

/// Namespaces a grant matches: one by name, or those whose labels a
/// selector matches.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GrantTarget {
    /// A namespace, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// The namespaces whose labels match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace_selector: Option<k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector>,
}

impl GrantTarget {
    /// Whether the target matches the namespace `name` with `labels`: it
    /// names it, or its selector matches the labels. A target with neither,
    /// or both, which the CRD refuses, matches nothing.
    pub fn matches(&self, name: &str, labels: &BTreeMap<String, String>) -> bool {
        match (&self.namespace, &self.namespace_selector) {
            (Some(ns), None) => ns == name,
            (None, Some(selector)) => selects(selector, labels),
            _ => false,
        }
    }

    /// The target as people write it: the namespace it names, or its
    /// selector, such as `team=shop, tier in (web, api)`.
    pub fn describe(&self) -> String {
        match (&self.namespace, &self.namespace_selector) {
            (Some(ns), _) => ns.clone(),
            (None, Some(selector)) => {
                let labels = selector
                    .match_labels
                    .iter()
                    .flatten()
                    .map(|(k, v)| format!("{k}={v}"));
                let expressions = selector.match_expressions.iter().flatten().map(|e| {
                    let values = e.values.clone().unwrap_or_default().join(", ");
                    match e.operator.as_str() {
                        "Exists" => e.key.clone(),
                        "DoesNotExist" => format!("!{}", e.key),
                        op => format!("{} {} ({values})", e.key, op.to_lowercase()),
                    }
                });
                let all: Vec<String> = labels.chain(expressions).collect();
                if all.is_empty() {
                    "every namespace".to_owned()
                } else {
                    all.join(", ")
                }
            }
            (None, None) => String::new(),
        }
    }
}

/// Whether a label selector matches `labels`, as Kubernetes matches them;
/// an empty selector matches every namespace.
fn selects(
    selector: &k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector,
    labels: &BTreeMap<String, String>,
) -> bool {
    let by_label = selector
        .match_labels
        .iter()
        .flatten()
        .all(|(k, v)| labels.get(k) == Some(v));
    let by_expression = selector.match_expressions.iter().flatten().all(|e| {
        let values = e.values.clone().unwrap_or_default();
        let value = labels.get(&e.key);
        match e.operator.as_str() {
            "In" => value.is_some_and(|v| values.contains(v)),
            "NotIn" => value.is_none_or(|v| !values.contains(v)),
            "Exists" => value.is_some(),
            "DoesNotExist" => value.is_none(),
            _ => false,
        }
    });
    by_label && by_expression
}

/// The CRD of [`ResourceGrant`], whose every target names a namespace or
/// selects namespaces, not both.
pub fn resource_grant_crd()
-> k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition {
    use kube::CustomResourceExt;
    let crd = ResourceGrant::crd();
    let mut value = serde_json::to_value(crd).expect("the CRD serialises");
    for version in value["spec"]["versions"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        let to =
            &mut version["schema"]["openAPIV3Schema"]["properties"]["spec"]["properties"]["to"];
        to["minItems"] = Value::from(1);
        to["items"]["x-kubernetes-validations"] = serde_json::json!([{
            "rule": "has(self.namespace) != has(self.namespaceSelector)",
            "message": "a target names a namespace or selects namespaces, not both",
        }]);
    }
    serde_json::from_value(value).expect("the CRD reads back")
}

/// One consumer's tenant of a shared resource, in the resource's namespace.
/// The controller creates it for an instance of another namespace whose
/// slot refers to the resource under a matching [`ResourceGrant`], and
/// deletes it with that instance; the resource renders the tenant for it,
/// and its outputs land in the claim's binding Secret, which the controller
/// copies to the consumer's namespace.
#[derive(CustomResource, Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[kube(
    group = "appbahn.cloud",
    version = "v1alpha1",
    kind = "ResourceClaim",
    namespaced,
    status = "ResourceClaimStatus",
    printcolumn = r#"{"name": "Resource", "type": "string", "jsonPath": ".spec.resource.name"}"#,
    printcolumn = r#"{"name": "Consumer", "type": "string", "jsonPath": ".spec.consumer.namespace"}"#,
    printcolumn = r#"{"name": "Ready", "type": "string", "jsonPath": ".status.conditions[?(@.type==\"Ready\")].status"}"#,
    printcolumn = r#"{"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"}"#
)]
pub struct ResourceClaimSpec {
    /// The shared resource, in the claim's namespace.
    pub resource: ResourceRef,
    /// The instance the tenant is for.
    pub consumer: ClaimConsumer,
}

/// The instance a claim holds a tenant for, and where its credentials go.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaimConsumer {
    /// Its namespace.
    pub namespace: String,
    /// Its kind.
    pub kind: String,
    /// Its name.
    pub name: String,
    /// The slot it fills with the shared resource.
    pub slot: String,
    /// The entry, in a list slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// The Secret in its namespace that the tenant's credentials are
    /// copied to.
    pub binding_secret: String,
}

/// What the shared resource reports about a claim.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResourceClaimStatus {
    /// `Ready`: whether the tenant is ready and its outputs written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,
    /// The objects the claim's tenant rendered, in its namespace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<RenderedObject>,
    /// The Secret, in the claim's namespace, with the tenant's outputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_secret: Option<String>,
    /// When the claim's entries in the resource's lists were marked for
    /// removal, once its objects were gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removing_since: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, LabelSelectorRequirement};

    #[test]
    fn a_grant_matches_a_namespace_by_name_or_by_its_labels() {
        let labels = BTreeMap::from([("team".to_owned(), "shop".to_owned())]);
        let by_name = GrantTarget {
            namespace: Some("shop".into()),
            namespace_selector: None,
        };
        assert!(by_name.matches("shop", &labels));
        assert!(!by_name.matches("billing", &labels));
        let selector =
            |labels: &[(&str, &str)], expressions: Vec<LabelSelectorRequirement>| GrantTarget {
                namespace: None,
                namespace_selector: Some(LabelSelector {
                    match_labels: Some(
                        labels
                            .iter()
                            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                            .collect(),
                    ),
                    match_expressions: Some(expressions),
                }),
            };
        assert!(selector(&[("team", "shop")], vec![]).matches("x", &labels));
        assert!(!selector(&[("team", "billing")], vec![]).matches("x", &labels));
        assert!(selector(&[], vec![]).matches("x", &BTreeMap::new()));
        let requirement = |operator: &str, values: &[&str]| LabelSelectorRequirement {
            key: "team".into(),
            operator: operator.into(),
            values: Some(values.iter().map(|v| (*v).to_owned()).collect()),
        };
        assert!(selector(&[], vec![requirement("In", &["shop", "x"])]).matches("x", &labels));
        assert!(!selector(&[], vec![requirement("NotIn", &["shop"])]).matches("x", &labels));
        assert!(selector(&[], vec![requirement("Exists", &[])]).matches("x", &labels));
        assert!(!selector(&[], vec![requirement("DoesNotExist", &[])]).matches("x", &labels));
        let both = GrantTarget {
            namespace: Some("shop".into()),
            namespace_selector: Some(LabelSelector::default()),
        };
        assert!(!both.matches("shop", &labels));
    }

    #[test]
    fn a_grant_target_reads_as_its_namespace_or_its_selector() {
        let by_name = GrantTarget {
            namespace: Some("shop".into()),
            namespace_selector: None,
        };
        assert_eq!(by_name.describe(), "shop");
        let selector = GrantTarget {
            namespace: None,
            namespace_selector: Some(LabelSelector {
                match_labels: Some(BTreeMap::from([("team".into(), "shop".into())])),
                match_expressions: Some(vec![
                    LabelSelectorRequirement {
                        key: "tier".into(),
                        operator: "In".into(),
                        values: Some(vec!["web".into(), "api".into()]),
                    },
                    LabelSelectorRequirement {
                        key: "frozen".into(),
                        operator: "DoesNotExist".into(),
                        values: None,
                    },
                ]),
            }),
        };
        assert_eq!(
            selector.describe(),
            "team=shop, tier in (web, api), !frozen"
        );
        let every = GrantTarget {
            namespace: None,
            namespace_selector: Some(LabelSelector::default()),
        };
        assert_eq!(every.describe(), "every namespace");
    }
}
