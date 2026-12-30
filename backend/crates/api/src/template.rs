//! The [`ResourceTemplate`] kind: what a template says, and what the
//! controller reports of it.

use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Condition;
use kube::CustomResource;
use kube::core::{ApiResource, GroupVersionKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{DELETE, DELETION_POLICY, RETAIN, Ui, any_object};

/// The label naming the template an object was generated from.
pub const TEMPLATE_LABEL: &str = "appbahn.cloud/template";

/// The annotation recording what a generated CRD was last generated from,
/// as JSON: its `kind`, its `version` and the `parameters` schema, so the
/// next version of the template can be checked against it, whatever edits
/// the CRD itself saw, and the kind is known while no template generates it.
pub const GENERATED_FROM: &str = "appbahn.cloud/generated-from";

/// The condition saying whether a template was accepted.
pub const ACCEPTED: &str = "Accepted";

/// The condition saying whether every CRD a template requires is installed,
/// on the template and on each of its instances.
pub const REQUIREMENTS_MET: &str = "RequirementsMet";

/// The reason of a `RequirementsMet=False` condition: a CRD the template
/// requires is not installed.
pub const MISSING_REQUIREMENT: &str = "MissingRequirement";

/// The fields of every generated kind's spec that the platform reserves:
/// a template may not define parameters with these names.
pub const RESERVED_FIELDS: [&str; 4] = [DELETION_POLICY, "dependencies", "adopt", "migrateFrom"];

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
    /// `readyWhen` holds: to the instance's status, and to the binding
    /// Secret of each contract the template provides.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outputs: BTreeMap<String, String>,
    /// Outputs the template cannot list, as an external secret store's
    /// keys differ from one instance to the next: one expression, `${…}`,
    /// over what outputs read, giving a map of text, each entry an output,
    /// such as `${secret(store.spec.target.name)}`. Every key it gives is
    /// secret, and counts toward no contract; a key `outputs` also lists,
    /// `type`, `provider`, or one a Secret cannot have stops the outputs.
    #[serde(
        rename = "outputsFrom",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub outputs_from: Option<String>,
    /// Conditions the template reports on its instances, by type, such as
    /// `Degraded`: each one expression, `${…}`, over what outputs
    /// read, giving a message. The condition is `True` with that message
    /// while it is not empty, and `False` while it is.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub conditions: BTreeMap<String, String>,
    /// The slots, by name: the other resources an instance uses, each of a
    /// contract. An instance fills each slot in `spec.dependencies`, and
    /// expressions read what fills it as `deps.<slot>`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub requires: BTreeMap<String, Slot>,
    /// How an instance's data can be restored: `volume`, `snapshot` or
    /// `backup`. A new instance's `adopt` may name only these paths.
    #[serde(rename = "restoreFrom", default, skip_serializing_if = "Vec::is_empty")]
    pub restore_from: Vec<String>,
    /// The kinds an operator creates between the objects an instance
    /// renders and the workloads the UI shows, each `<group>/<Kind>`, such
    /// as `core.strimzi.io/StrimziPodSet`. The UI follows owner references
    /// through them, and may read them, and nothing else, for it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observes: Vec<String>,
    /// The deletion policies the template honours, each once, the first
    /// being its instances' default: a template whose operator cannot
    /// delete an instance's data lists only `Retain`. None listed, the
    /// template honours both, and its default depends on whether it is
    /// stateful.
    #[serde(
        rename = "deletionPolicies",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub deletion_policies: Vec<DeletionPolicy>,
    /// How the UI shows the parameters: the form's groups and each
    /// parameter's widget. The parameter schema alone validates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<Ui>,
    /// What each consumer in another namespace gets, as its own tenant of
    /// an instance: only the instances of a template with a tenancy can be
    /// granted to other namespaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenancy: Option<Tenancy>,
}

/// What deleting an instance does to its data.
#[derive(
    Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord,
)]
pub enum DeletionPolicy {
    /// The data goes with the instance.
    Delete,
    /// The data stays.
    Retain,
}

impl DeletionPolicy {
    /// The policy as an instance's `deletionPolicy` says it.
    pub fn as_str(self) -> &'static str {
        match self {
            DeletionPolicy::Delete => DELETE,
            DeletionPolicy::Retain => RETAIN,
        }
    }
}

/// A template's tenancy: the objects each claim on an instance renders in
/// the instance's namespace, the entries it adds to lists of the
/// instance's own objects, and the outputs of the contract it gives its
/// consumer.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Tenancy {
    /// The contract each consumer gets, such as `postgresql/v1`.
    pub contract: String,
    /// The objects rendered once per claim, in the instance's namespace.
    /// Expressions read the claim as `claim`, and the instance's own
    /// objects by their ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manifests: Vec<Manifest>,
    /// Lists of the instance's own objects that hold an entry per claim,
    /// such as CloudNativePG's `spec.managed.roles`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aggregate: Vec<Aggregate>,
    /// When a claim's tenant is ready: a CEL expression, `${…}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_when: Option<String>,
    /// The outputs of the tenant, by key, written to the claim's binding
    /// Secret once it is ready.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outputs: BTreeMap<String, String>,
}

/// A list of one of an instance's own objects that holds an entry per
/// claim. The instance assembles it from all its claims, sorted by key, and
/// applies it as one field it owns, after the entries its own manifest
/// gives.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Aggregate {
    /// The id of the instance's manifest whose object holds the list.
    pub manifest: String,
    /// The list's path in that object, such as `spec.managed.roles`.
    pub field: String,
    /// The field of an entry that tells entries apart, such as `name`.
    pub key: String,
    /// A claim's entry: an object with `${…}` expressions that read only
    /// `claim`, `params` and `resource`.
    #[schemars(schema_with = "any_object")]
    pub entry: Value,
    /// Merged over the entry of a claim that is being deleted, once its
    /// objects are gone, such as `{ensure: absent}`: the operator's marker
    /// for removing it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "any_object")]
    pub absent: Option<Value>,
    /// When the operator reports a removed entry gone, so it may leave the
    /// list: a CEL expression, `${…}`, over `claim` and the instance's
    /// objects. Without one, the entry leaves with the claim's objects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<String>,
}

impl ResourceTemplateSpec {
    /// The group and kind of each entry of `observes` that has the form
    /// `<group>/<Kind>`, in order.
    pub fn observed_kinds(&self) -> impl Iterator<Item = (&str, &str)> {
        self.observes
            .iter()
            .filter_map(|entry| observed_kind(entry))
    }

    /// The group and kind of each object a manifest renders that the UI
    /// may read: those whose `apiVersion` and `kind` are written out, of a
    /// named group but RBAC, and not named `Secret`; each once, in order.
    pub fn rendered_kinds(&self) -> Vec<(&str, &str)> {
        let mut kinds: Vec<(&str, &str)> = Vec::new();
        for manifest in &self.manifests {
            let (Some(api_version), Some(kind)) = (
                manifest.template["apiVersion"].as_str(),
                manifest.template["kind"].as_str(),
            ) else {
                continue;
            };
            let Some((group, _)) = api_version.split_once('/') else {
                continue;
            };
            let written = |s: &str| !s.is_empty() && !s.contains("${");
            let readable = written(group)
                && written(kind)
                && group != RBAC_GROUP
                && !kind.eq_ignore_ascii_case("secret");
            if readable && !kinds.contains(&(group, kind)) {
                kinds.push((group, kind));
            }
        }
        kinds
    }

    /// Whether a manifest renders a PersistentVolumeClaim.
    pub fn renders_volumes(&self) -> bool {
        self.manifests.iter().any(Manifest::renders_volume)
    }

    /// Whether the template is stateful: it renders a
    /// PersistentVolumeClaim, or declares `restoreFrom`. Deleting an
    /// instance of it keeps its data by default. The volumes an operator
    /// creates for an instance are the operator's: the template maps its
    /// parameters into the operator's object, and AppBahn does not track
    /// them.
    pub fn stateful(&self) -> bool {
        self.renders_volumes() || !self.restore_from.is_empty()
    }
}

/// The group and kind of an entry of `observes`, `<group>/<Kind>`; none
/// when it has another form.
pub fn observed_kind(entry: &str) -> Option<(&str, &str)> {
    entry
        .split_once('/')
        .filter(|(group, kind)| !group.is_empty() && !kind.is_empty() && !kind.contains('/'))
}

/// The ClusterRole the controller keeps with read access to every kind an
/// accepted template observes; it joins the UI's read-only role.
pub const OBSERVED_ROLE: &str = "appbahn-ui-observed";

/// The ClusterRole the controller keeps with read access to every kind an
/// accepted template renders, as [`ResourceTemplateSpec::rendered_kinds`]
/// lists them; it joins the UI's read-only role.
pub const RENDERED_ROLE: &str = "appbahn-ui-rendered";

/// The API group of Kubernetes' RBAC, whose kinds the UI never reads.
pub const RBAC_GROUP: &str = "rbac.authorization.k8s.io";

/// The name of the slot that takes any number of resources, each under a
/// name the instance gives it, as `spec.dependencies.<name>`.
pub const ANY_SLOT: &str = "*";

/// A slot of a template: a resource of a contract that an instance uses.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    /// The contract a resource that fills the slot provides, such as
    /// `postgresql/v1`. Only the slot `*` may leave it out: each resource
    /// then gives the contract its template provides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<String>,
    /// Whether an instance may leave the slot empty.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// Whether the slot is a list: each entry has a name of its own and a
    /// resource that fills it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multiple: bool,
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

    /// The API resource of the generated kind.
    pub fn api_resource(&self) -> ApiResource {
        let gvk = GroupVersionKind::gvk(&self.group, &self.version, &self.kind);
        ApiResource::from_gvk_with_plural(&gvk, &self.plural)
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
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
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
    /// Whether the manifest renders an object at all: one expression,
    /// `${…}`, of type `bool`, over the instance's own spec and its slots,
    /// such as `${has(deps.backup)}`. While it is false, the manifest
    /// renders nothing, and an object it rendered before is deleted. No
    /// other expression may read such a manifest.
    #[serde(
        rename = "includeWhen",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub include_when: Option<String>,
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

impl Manifest {
    /// Whether the manifest renders a PersistentVolumeClaim.
    pub fn renders_volume(&self) -> bool {
        self.template["apiVersion"] == "v1" && self.template["kind"] == "PersistentVolumeClaim"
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
}
