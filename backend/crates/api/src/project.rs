//! The [`Project`] kind: environments, each a namespace the controller
//! labels.

use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::LimitRangeItem;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::DELETE;

/// The label on an environment's namespace naming its project.
pub const PROJECT_LABEL: &str = "appbahn.cloud/project";

/// The label on an environment's namespace naming its environment.
pub const ENVIRONMENT_LABEL: &str = "appbahn.cloud/environment";

/// The annotation on an environment's namespace holding the environment's
/// deletion policy, [`ORPHAN`] or [`DELETE`], as the controller last applied
/// it: what removing the environment does to the namespace.
pub const ENVIRONMENT_DELETION_POLICY: &str = "appbahn.cloud/deletion-policy";

/// The deletion policy that keeps an environment's namespace when the
/// environment is removed, the default.
pub const ORPHAN: &str = "Orphan";

/// The finalizer on a [`Project`] with an environment whose deletion policy
/// is [`DELETE`]: deleting the project first deletes those namespaces.
pub const ENVIRONMENTS_FINALIZER: &str = "appbahn.cloud/environments";

/// A project: the teams that own it and its persistent environments, each a
/// namespace. Cluster-scoped and authored in Git. The controller creates and
/// labels each environment's namespace, and keeps a namespace whose
/// environment is removed, unless its deletion policy says otherwise.
#[derive(CustomResource, Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[kube(
    group = "appbahn.cloud",
    version = "v1alpha1",
    kind = "Project",
    status = "ProjectStatus",
    printcolumn = r#"{"name": "Environments", "type": "string", "jsonPath": ".spec.environments[*].name"}"#,
    printcolumn = r#"{"name": "Ready", "type": "string", "jsonPath": ".status.conditions[?(@.type==\"Ready\")].status"}"#,
    printcolumn = r#"{"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSpec {
    /// The teams that own the project, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owners: Vec<String>,
    /// The persistent environments, such as `dev` and `prod`, each with a
    /// name of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environments: Vec<Environment>,
}

/// A persistent environment of a project.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    /// Its name, such as `dev`.
    pub name: String,
    /// Where it runs: one namespace of this cluster, which no other
    /// environment of the project names.
    pub targets: Vec<EnvironmentTarget>,
    /// What removing the environment does to its namespace: `Orphan`, the
    /// default, keeps it running; `Delete` deletes it.
    #[serde(default)]
    pub deletion_policy: EnvironmentDeletionPolicy,
    /// The hard limits of the ResourceQuota `appbahn` the controller keeps
    /// in its namespace, such as `requests.memory: 8Gi`; none, the default,
    /// keeps none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub quota: BTreeMap<String, Quantity>,
    /// The items of the LimitRange `appbahn` the controller keeps in its
    /// namespace, such as the requests a container gets when it sets none;
    /// none, the default, keeps none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<LimitRangeItem>,
}

/// The name of the ResourceQuota and the LimitRange the controller keeps in
/// an environment's namespace.
pub const QUOTA: &str = "appbahn";

/// The namespace an environment runs in.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct EnvironmentTarget {
    /// The namespace, created when it does not exist.
    pub namespace: String,
}

/// What removing an environment does to its namespace.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub enum EnvironmentDeletionPolicy {
    /// The namespace keeps running, and is re-attached when the environment
    /// is added back.
    #[default]
    Orphan,
    /// The namespace is deleted.
    Delete,
}

impl EnvironmentDeletionPolicy {
    /// The policy as written: [`ORPHAN`] or [`DELETE`].
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Orphan => ORPHAN,
            Self::Delete => DELETE,
        }
    }
}

/// What the controller found when it last reconciled a project.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectStatus {
    /// `Ready`: whether every environment's namespace is in place, and why
    /// not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,
    /// The generation the status describes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,
    /// Each environment, in the order of the spec, with its namespace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environments: Vec<EnvironmentStatus>,
    /// The namespaces of environments the project no longer has, which
    /// keep running, sorted by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orphaned: Vec<OrphanedNamespace>,
}

/// An environment's namespace, and whether it is in place.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentStatus {
    /// The environment.
    pub name: String,
    /// Its namespace.
    pub namespace: String,
    /// Whether the namespace exists and carries the environment's labels.
    pub ready: bool,
    /// Why it is not ready.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// A namespace that still carries a project's label, of an environment the
/// project no longer has.
#[derive(
    Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord,
)]
pub struct OrphanedNamespace {
    /// The namespace.
    pub namespace: String,
    /// The environment it was, by its label.
    pub environment: String,
}

/// The CRD of [`Project`]: a name that fits a label value, environments
/// with names and namespaces Kubernetes accepts, each with one target, and
/// no two of them with the same name or namespace.
pub fn project_crd()
-> k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition {
    use kube::CustomResourceExt;
    let dns_label = serde_json::json!({
        "maxLength": 63,
        "pattern": "^[a-z0-9]([-a-z0-9]*[a-z0-9])?$",
    });
    let mut value = serde_json::to_value(Project::crd()).expect("the CRD serialises");
    for version in value["spec"]["versions"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        let root = &mut version["schema"]["openAPIV3Schema"];
        root["x-kubernetes-validations"] = serde_json::json!([{
            "rule": "self.metadata.name.size() <= 63",
            "message": "a project's name is the value of its namespaces' label: at most 63 characters",
        }]);
        let spec = &mut root["properties"]["spec"];
        spec["properties"]["owners"]["maxItems"] = Value::from(32);
        spec["properties"]["owners"]["items"]["maxLength"] = Value::from(253);
        let environments = &mut spec["properties"]["environments"];
        environments["maxItems"] = Value::from(32);
        environments["x-kubernetes-list-type"] = Value::from("map");
        environments["x-kubernetes-list-map-keys"] = serde_json::json!(["name"]);
        // Mapped to the namespaces first: a rule that compares the
        // environments with each other directly costs too much for the API
        // server's estimate.
        environments["x-kubernetes-validations"] = serde_json::json!([{
            "rule": "self.all(e, self.map(f, f.targets[0].namespace).filter(n, n == e.targets[0].namespace).size() == 1)",
            "message": "two environments name the same namespace",
        }]);
        let environment = &mut environments["items"]["properties"];
        merge_into(&mut environment["name"], &dns_label);
        let targets = &mut environment["targets"];
        targets["minItems"] = Value::from(1);
        targets["maxItems"] = Value::from(1);
        merge_into(&mut targets["items"]["properties"]["namespace"], &dns_label);
        // Quantities are written as numbers or strings, as in Kubernetes'
        // own kinds.
        environment["quota"]["additionalProperties"] = quantity();
        environment["quota"]["maxProperties"] = Value::from(64);
        let limits = &mut environment["limits"];
        limits["maxItems"] = Value::from(8);
        for field in [
            "default",
            "defaultRequest",
            "max",
            "min",
            "maxLimitRequestRatio",
        ] {
            limits["items"]["properties"][field]["additionalProperties"] = quantity();
        }
    }
    serde_json::from_value(value).expect("the CRD reads back")
}

/// The schema of a quantity, such as `8Gi` or `2`.
fn quantity() -> Value {
    serde_json::json!({
        "anyOf": [{"type": "integer"}, {"type": "string"}],
        "pattern": "^(\\+|-)?(([0-9]+(\\.[0-9]*)?)|(\\.[0-9]+))(([KMGTPE]i)|[numkMGTPE]|([eE](\\+|-)?(([0-9]+(\\.[0-9]*)?)|(\\.[0-9]+))))?$",
        "x-kubernetes-int-or-string": true,
    })
}

/// Adds the keys of the object `extra` to the object `schema`.
fn merge_into(schema: &mut Value, extra: &Value) {
    if let (Some(schema), Some(extra)) = (schema.as_object_mut(), extra.as_object()) {
        schema.extend(extra.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_project_kind_is_cluster_scoped_and_its_environments_are_namespaces() {
        let crd = project_crd();
        assert_eq!(crd.metadata.name.as_deref(), Some("projects.appbahn.cloud"));
        assert_eq!(crd.spec.scope, "Cluster");
        let schema = serde_json::to_value(&crd.spec.versions[0].schema).expect("json");
        let spec = &schema["openAPIV3Schema"]["properties"]["spec"];
        let environments = &spec["properties"]["environments"];
        assert_eq!(environments["x-kubernetes-list-map-keys"], json!(["name"]));
        let environment = &environments["items"]["properties"];
        assert_eq!(environment["targets"]["maxItems"], 1);
        assert_eq!(
            environment["targets"]["items"]["properties"]["namespace"]["maxLength"],
            63
        );
        assert_eq!(environment["deletionPolicy"]["default"], "Orphan");
        assert_eq!(
            environment["deletionPolicy"]["enum"],
            json!(["Orphan", "Delete"])
        );
        let project: ProjectSpec = serde_json::from_value(json!({
            "owners": ["checkout"],
            "environments": [
                {"name": "dev", "targets": [{"namespace": "shop-dev"}]},
                {"name": "scratch", "targets": [{"namespace": "shop-scratch"}], "deletionPolicy": "Delete"},
            ],
        }))
        .expect("a project");
        assert_eq!(
            project.environments[0].deletion_policy,
            EnvironmentDeletionPolicy::Orphan
        );
        assert_eq!(project.environments[1].deletion_policy.as_str(), DELETE);
    }
}
