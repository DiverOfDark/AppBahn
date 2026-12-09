//! The kinds of AppBahn's own API, in the group `appbahn.cloud`, and the
//! status every kind generated from a template shares.
//!
//! A [`ResourceTemplate`] defines a template. Applying one generates a
//! namespaced CRD whose instances developers create; the template's
//! [`Condition`]s say whether it was accepted, and why not, and whether the
//! operator CRDs it requires are installed. A [`Contract`]
//! names the outputs a template that provides it must write.

use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The group of AppBahn's own kinds.
pub const GROUP: &str = "appbahn.cloud";

/// The field manager of every object AppBahn writes.
pub const FIELD_MANAGER: &str = "appbahn";

/// The label marking the objects AppBahn manages, with the value [`MANAGER`].
pub const MANAGED_BY: &str = "app.kubernetes.io/managed-by";

/// The value of the managed-by label on every object AppBahn generates.
pub const MANAGER: &str = "appbahn";

/// The label naming the template an object was generated from.
pub const TEMPLATE_LABEL: &str = "appbahn.cloud/template";

/// The annotation recording what a generated CRD was last generated from,
/// as JSON: its `kind`, its `version` and the `parameters` schema, so the
/// next version of the template can be checked against it, whatever edits
/// the CRD itself saw, and the kind is known while no template generates it.
pub const GENERATED_FROM: &str = "appbahn.cloud/generated-from";

/// The annotation on a rendered object naming the manifest it was rendered
/// from.
pub const MANIFEST_ANNOTATION: &str = "appbahn.cloud/manifest";

/// The annotation on an object a manifest with `forEach` rendered: the key
/// of its item, part of the object's identity.
pub const KEY_ANNOTATION: &str = "appbahn.cloud/key";

/// The annotation on a binding Secret naming the contract it was written
/// for, such as `postgresql/v1`.
pub const CONTRACT_ANNOTATION: &str = "appbahn.cloud/contract";

/// The CRD category every generated kind joins: `kubectl get appbahn` lists
/// the instances of every template.
pub const CATEGORY: &str = "appbahn";

/// The label that adds a ClusterRole's rules to the UI's read-only role: the
/// controller puts it on the role that reads each generated kind, so the UI's
/// shared cache can follow every kind and nothing else.
pub const AGGREGATE_TO_UI: &str = "rbac.appbahn.cloud/aggregate-to-ui";

/// The condition saying whether a template was accepted.
pub const ACCEPTED: &str = "Accepted";

/// The condition saying whether every CRD a template requires is installed,
/// on the template and on each of its instances.
pub const REQUIREMENTS_MET: &str = "RequirementsMet";

/// The reason of a `RequirementsMet=False` condition: a CRD the template
/// requires is not installed.
pub const MISSING_REQUIREMENT: &str = "MissingRequirement";

/// The condition saying whether an instance's objects were rendered and
/// applied.
pub const RENDERED: &str = "Rendered";

/// The condition saying whether an instance is ready, by its template's
/// `readyWhen`.
pub const READY: &str = "Ready";

/// The fields of every generated kind's spec that the platform reserves:
/// a template may not define parameters with these names.
pub const RESERVED_FIELDS: [&str; 4] = ["deletionPolicy", "dependencies", "adopt", "migrateFrom"];

/// A template: the kind it generates, its parameters and the objects an
/// instance renders to. Cluster-scoped and authored in Git.
#[derive(CustomResource, Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[kube(
    group = "appbahn.cloud",
    version = "v1alpha1",
    kind = "ResourceTemplate",
    status = "ResourceTemplateStatus",
    shortname = "rt",
    printcolumn = r#"{"name": "Kind", "type": "string", "jsonPath": ".spec.crd.kind"}"#,
    printcolumn = r#"{"name": "Version", "type": "string", "jsonPath": ".spec.templateVersion"}"#,
    printcolumn = r#"{"name": "Accepted", "type": "string", "jsonPath": ".status.conditions[?(@.type==\"Accepted\")].status"}"#,
    printcolumn = r#"{"name": "Requirements", "type": "string", "jsonPath": ".status.conditions[?(@.type==\"RequirementsMet\")].status"}"#,
    printcolumn = r#"{"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTemplateSpec {
    /// The kind the template generates.
    pub crd: CrdIdentity,
    /// The template's own release, such as `1.2.0`.
    pub template_version: String,
    /// The CRDs of the operators the template renders objects of. While one
    /// is not installed, the kind is still generated, but nothing renders.
    #[serde(
        rename = "requiredCRDs",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub required_crds: Vec<RequiredCrd>,
    /// How to install the operators the template requires: a link to their
    /// install docs, or a Helm or Argo CD snippet. Shown where a required
    /// CRD is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_hint: Option<String>,
    /// The parameters' OpenAPI v3 schema, an object: it becomes the spec of
    /// the generated kind, next to the reserved fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "any_object")]
    pub parameters: Option<Value>,
    /// The objects an instance renders to, each with an id other manifests'
    /// expressions use to read it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manifests: Vec<Manifest>,
    /// When an instance is ready: a CEL expression, `${…}`, over its
    /// parameters and rendered objects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_when: Option<String>,
    /// The contracts the template provides, such as `postgresql/v1`: each
    /// gets a binding Secret holding the outputs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<String>,
    /// The outputs, by key: text with `${…}` expressions over the
    /// parameters, the rendered objects and `secret(name)`, written once
    /// `readyWhen` holds.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outputs: BTreeMap<String, String>,
}

/// The identity of the CRD a template generates.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct CrdIdentity {
    /// The API group, such as `templates.appbahn.cloud`.
    pub group: String,
    /// The kind, such as `Postgres`.
    pub kind: String,
    /// The plural resource name, such as `postgres`.
    pub plural: String,
    /// The one API version, such as `v1`.
    pub version: String,
}

impl CrdIdentity {
    /// The generated CRD's name, `<plural>.<group>`.
    pub fn crd_name(&self) -> String {
        format!("{}.{}", self.plural, self.group)
    }
}

/// A kind an operator's CRD serves, which a template requires.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub struct RequiredCrd {
    /// Its group and version, such as `postgresql.cnpg.io/v1`.
    pub api_version: String,
    /// Its kind, such as `Cluster`.
    pub kind: String,
}

impl RequiredCrd {
    /// Its group and version, or `None` for an `apiVersion` with no group.
    pub fn group_version(&self) -> Option<(&str, &str)> {
        self.api_version.split_once('/')
    }
}

impl std::fmt::Display for RequiredCrd {
    /// Such as `Cluster (postgresql.cnpg.io/v1)`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.kind, self.api_version)
    }
}

/// One object an instance renders to.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct Manifest {
    /// The name expressions read this object by, such as `db`.
    pub id: String,
    /// The object, with `${…}` expressions in its values.
    #[schemars(schema_with = "any_object")]
    pub template: Value,
    /// Fields of the object set when it is created but never taken back,
    /// because something else, such as its operator, writes them: paths
    /// such as `spec.instances` or `metadata.annotations['example.com/x']`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub yields: Vec<String>,
    /// Renders one object per item of a list from the instance's own spec,
    /// such as `${params.topics}`; `${each}` is the item. Needs a `key`.
    #[serde(rename = "forEach", default, skip_serializing_if = "Option::is_none")]
    pub for_each: Option<String>,
    /// With `forEach`: the identity of an item's object, unique among the
    /// items, such as `${each.name}`. Reordering the list changes no object;
    /// removing an item deletes exactly its object. Other manifests read an
    /// item's object by its key: `${topics['orders'].metadata.uid}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Fields of an operator's custom resource spec that may hold a secret
    /// value inline, such as `spec.bootstrap.password`, for an operator that
    /// takes a credential nowhere else. Never a ConfigMap's field or an
    /// annotation.
    #[serde(
        rename = "inlineSecrets",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub inline_secrets: Vec<String>,
}

/// A contract: the output keys a template that provides it writes to its
/// binding Secret, and which of them are secret. Cluster-scoped; the
/// contract `postgresql/v1` is the object named `postgresql-v1`.
#[derive(CustomResource, Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[kube(
    group = "appbahn.cloud",
    version = "v1alpha1",
    kind = "Contract",
    printcolumn = r#"{"name": "Keys", "type": "string", "jsonPath": ".spec.keys[*].name"}"#,
    printcolumn = r#"{"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct ContractSpec {
    /// What the contract stands for, in a sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The keys every provider writes.
    pub keys: Vec<ContractKey>,
}

/// One key of a contract.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct ContractKey {
    /// The key, such as `host` or `ca.crt`.
    pub name: String,
    /// Whether its value is secret: it may land only in Secrets, and the
    /// UI masks it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
}

/// A reference to a contract, `<name>/<version>`, such as `postgresql/v1`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContractRef {
    /// Its name, such as `postgresql`: the binding Secret's `type`.
    pub name: String,
    /// Its version, such as `v1`.
    pub version: String,
}

impl ContractRef {
    /// Reads `<name>/<version>`: a name that is a lowercase DNS label, and
    /// a version such as `v1` or `v2beta1`.
    pub fn parse(text: &str) -> Result<ContractRef, String> {
        let bad = || {
            format!(
                "{text:?} is not a contract such as postgresql/v1: a lowercase name, a slash and a version"
            )
        };
        let (name, version) = text.split_once('/').ok_or_else(bad)?;
        if !is_dns_label(name) || name.len() > 50 || !is_version(version) {
            return Err(bad());
        }
        Ok(ContractRef {
            name: name.to_owned(),
            version: version.to_owned(),
        })
    }

    /// The name of the `Contract` object: `<name>-<version>`.
    pub fn object_name(&self) -> String {
        format!("{}-{}", self.name, self.version)
    }
}

impl std::fmt::Display for ContractRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.name, self.version)
    }
}

/// A lowercase DNS label, such as a namespace's or a plural's name.
pub fn is_dns_label(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

/// `v1`, `v2beta1`, `v1alpha3`: a Kubernetes API version.
pub fn is_version(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('v') else {
        return false;
    };
    let digits =
        |s: &str| !s.is_empty() && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit());
    let major_end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let (major, tail) = rest.split_at(major_end);
    if !digits(major) {
        return false;
    }
    tail.is_empty()
        || ["alpha", "beta"]
            .iter()
            .any(|p| tail.strip_prefix(p).is_some_and(digits))
}

/// One output as an instance's status lists it: its key, whether it is
/// secret, and the value of one that is not. A secret value is only ever in
/// the binding Secret.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OutputStatus {
    /// The key, such as `host`.
    pub name: String,
    /// Whether the value is secret.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required))]
    pub secret: bool,
    /// The value, for a key that is not secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl OutputStatus {
    /// The outputs a generated kind's status lists, skipping any entry it
    /// cannot read.
    pub fn from_status(status: &Value) -> Vec<OutputStatus> {
        status["outputs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| serde_json::from_value(o.clone()).ok())
            .collect()
    }
}

/// An object an instance rendered and applied, as its status lists it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RenderedObject {
    /// Its `apiVersion`, such as `v1` or `apps/v1`.
    pub api_version: String,
    /// Its kind, such as `ConfigMap`.
    pub kind: String,
    /// Its name, in the instance's namespace.
    pub name: String,
    /// The id of the manifest it was rendered from.
    pub manifest: String,
    /// The key of its item, for a manifest with `forEach`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl RenderedObject {
    /// The rendered objects a generated kind's status lists, skipping any
    /// entry it cannot read.
    pub fn from_status(status: &Value) -> Vec<RenderedObject> {
        status["objects"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| serde_json::from_value(o.clone()).ok())
            .collect()
    }

    /// The group of its `apiVersion`: empty for the core group.
    pub fn group(&self) -> &str {
        self.api_version
            .split_once('/')
            .map_or("", |(group, _)| group)
    }

    /// Whether `other` is the same object: the same group, kind and name.
    /// The API version may differ, as one object is served at several.
    pub fn same_object(&self, other: &RenderedObject) -> bool {
        self.group() == other.group() && self.kind == other.kind && self.name == other.name
    }
}

/// What the controller found when it last checked a template.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTemplateStatus {
    /// `Accepted`, with the reason and message of a rejection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,
    /// The generation the conditions describe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,
    /// The instances of the kind the template generates, sorted by
    /// namespace and name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instances: Vec<InstanceRef>,
}

/// An instance, by its namespace and name.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
pub struct InstanceRef {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
}

/// An object of any shape, kept as written.
fn any_object(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "x-kubernetes-preserve-unknown-fields": true,
    })
}

/// The schema of the status every generated kind shares: its conditions,
/// the generation they describe, the template and the template version that
/// last rendered it, the objects it rendered, the name of its binding Secret,
/// its outputs (the values of those that are not secret) and the resources
/// that use it.
pub fn generated_status_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "conditions": {
                "type": "array",
                "x-kubernetes-list-type": "map",
                "x-kubernetes-list-map-keys": ["type"],
                "items": {
                    "type": "object",
                    "required": ["type", "status", "lastTransitionTime"],
                    "properties": {
                        "type": {"type": "string"},
                        "status": {"type": "string", "enum": ["True", "False", "Unknown"]},
                        "reason": {"type": "string"},
                        "message": {"type": "string"},
                        "lastTransitionTime": {"type": "string", "format": "date-time"},
                        "observedGeneration": {"type": "integer", "format": "int64"},
                    },
                },
            },
            "observedGeneration": {"type": "integer", "format": "int64"},
            "template": {"type": "string"},
            "templateVersion": {"type": "string"},
            "objects": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["apiVersion", "kind", "name", "manifest"],
                    "properties": {
                        "apiVersion": {"type": "string"},
                        "kind": {"type": "string"},
                        "name": {"type": "string"},
                        "manifest": {"type": "string"},
                        "key": {"type": "string"},
                    },
                },
            },
            "bindingSecret": {"type": "string"},
            "outputs": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["name", "secret"],
                    "properties": {
                        "name": {"type": "string"},
                        "secret": {"type": "boolean"},
                        "value": {"type": "string"},
                    },
                },
            },
            "usedBy": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["kind", "name"],
                    "properties": {
                        "kind": {"type": "string"},
                        "name": {"type": "string"},
                        "namespace": {"type": "string"},
                    },
                },
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kube::CustomResourceExt;

    #[test]
    fn the_template_kind_is_cluster_scoped_in_appbahn_cloud() {
        let crd = ResourceTemplate::crd();
        assert_eq!(
            crd.metadata.name.as_deref(),
            Some("resourcetemplates.appbahn.cloud")
        );
        assert_eq!(crd.spec.scope, "Cluster");
        assert_eq!(crd.spec.versions.len(), 1);
        assert_eq!(crd.spec.versions[0].name, "v1alpha1");
        assert!(
            crd.spec.versions[0]
                .subresources
                .as_ref()
                .is_some_and(|s| s.status.is_some())
        );
    }

    #[test]
    fn a_template_reads_from_yaml_as_written() {
        let spec: ResourceTemplateSpec = serde_json::from_value(serde_json::json!({
            "crd": {"group": "templates.appbahn.cloud", "kind": "Postgres", "plural": "postgres", "version": "v1"},
            "templateVersion": "1.2.0",
            "requiredCRDs": [{"apiVersion": "postgresql.cnpg.io/v1", "kind": "Cluster"}],
            "installHint": "https://cloudnative-pg.io/docs/installation",
            "parameters": {"type": "object", "properties": {"size": {"type": "string"}}},
            "manifests": [{"id": "db", "template": {"apiVersion": "v1", "kind": "ConfigMap"}, "yields": ["data.size"]}],
            "readyWhen": "${true}",
        }))
        .expect("a template");
        assert_eq!(spec.crd.crd_name(), "postgres.templates.appbahn.cloud");
        assert_eq!(spec.manifests[0].id, "db");
        assert_eq!(spec.manifests[0].yields, ["data.size"]);
        let required = &spec.required_crds[0];
        assert_eq!(required.group_version(), Some(("postgresql.cnpg.io", "v1")));
        assert_eq!(required.to_string(), "Cluster (postgresql.cnpg.io/v1)");
        assert_eq!(
            spec.install_hint.as_deref(),
            Some("https://cloudnative-pg.io/docs/installation")
        );
        let back = serde_json::to_value(&spec).expect("json");
        assert_eq!(
            back["requiredCRDs"][0]["apiVersion"],
            "postgresql.cnpg.io/v1"
        );
    }

    #[test]
    fn the_contract_kind_is_cluster_scoped_in_appbahn_cloud() {
        let crd = Contract::crd();
        assert_eq!(
            crd.metadata.name.as_deref(),
            Some("contracts.appbahn.cloud")
        );
        assert_eq!(crd.spec.scope, "Cluster");
        let contract: ContractSpec = serde_json::from_value(serde_json::json!({
            "keys": [{"name": "host"}, {"name": "password", "secret": true}],
        }))
        .expect("a contract");
        assert!(!contract.keys[0].secret);
        assert!(contract.keys[1].secret);
    }

    #[test]
    fn a_contract_reference_is_a_name_and_a_version() {
        let parsed = ContractRef::parse("kafka-topic/v1").expect("a contract");
        assert_eq!(parsed.name, "kafka-topic");
        assert_eq!(parsed.object_name(), "kafka-topic-v1");
        assert_eq!(parsed.to_string(), "kafka-topic/v1");
        for bad in [
            "postgresql",
            "Postgres/v1",
            "pg/1",
            "pg/v1/x",
            "/v1",
            "pg/v01",
            "-pg/v1",
        ] {
            assert!(ContractRef::parse(bad).is_err(), "{bad}");
        }
    }
}
