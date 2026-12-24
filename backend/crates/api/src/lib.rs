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
use kube::core::{ApiResource, GroupVersionKind};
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

/// The label, with the value `"true"`, that makes a Secret an instance's
/// parameters Secret, `<instance>-<kind>-parameters`, which holds the
/// values of its template's secret parameters: AppBahn reads no Secret of
/// that name without it.
pub const PARAMETERS_LABEL: &str = "appbahn.cloud/parameters";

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

/// The condition saying whether every resource that fills an instance's
/// slots is ready, on the instances of a template with `requires`.
pub const DEPENDENCIES_READY: &str = "DependenciesReady";

/// The finalizer on a resource that other resources use: deleting it waits
/// until none does, unless its namespace is being deleted.
pub const IN_USE_FINALIZER: &str = "appbahn.cloud/in-use";

/// The condition saying whether an instance is ready, by its template's
/// `readyWhen`.
pub const READY: &str = "Ready";

/// The condition saying whether deleting an instance keeps its data, on
/// the instances of a stateful template and on those whose deletion policy
/// is [`RETAIN`].
pub const DATA_PROTECTED: &str = "DataProtected";

/// The field of a generated kind's spec that says what deleting an instance
/// does to its data: [`RETAIN`] or [`DELETE`].
pub const DELETION_POLICY: &str = "deletionPolicy";

/// The deletion policy that keeps an instance's data, the default of a
/// stateful template.
pub const RETAIN: &str = "Retain";

/// The deletion policy that deletes an instance's data with it.
pub const DELETE: &str = "Delete";

/// The finalizer on an instance whose deletion policy is `Delete`: deleting
/// it first makes its volumes' PersistentVolumes go with their claims.
pub const VOLUMES_FINALIZER: &str = "appbahn.cloud/volumes";

/// The finalizer on an instance that fills a slot with a resource of
/// another namespace: deleting it first deletes its claims there.
pub const CLAIMS_FINALIZER: &str = "appbahn.cloud/claims";

/// The finalizer on a [`ResourceClaim`]: deleting it waits until its
/// tenant is removed from the shared resource.
pub const TENANT_FINALIZER: &str = "appbahn.cloud/tenant";

/// The annotation on a PersistentVolume AppBahn keeps after its claim is
/// deleted, naming the instance it held the data of, as
/// `<namespace>/<kind>/<name>`.
pub const RETAINED_FROM: &str = "appbahn.cloud/retained-from";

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

/// The UI hints of a template.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Ui {
    /// The template's name as people read it, such as `Postgres` or
    /// `Web app`; without it, the generated kind's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// One sentence on what an instance is, shown where people pick what to
    /// create.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The icon its instances show; without it, a generic one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    /// What its instances are to the people who use them: apps, or what
    /// apps use. It groups the list of what can be created, and an app's
    /// instances show as apps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    /// How the form shows its groups; without it, one under another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    /// The form's groups, in order, each with its parameters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<UiGroup>,
    /// The widget of each parameter, by its name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub widgets: BTreeMap<String, Widget>,
    /// How the instance's view shows each output, by its key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outputs: BTreeMap<String, OutputHint>,
    /// The columns of the instance list, in order, which are also the
    /// printer columns of the generated kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<UiColumn>,
}

/// The icon of a template's instances, from a fixed set.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub enum Icon {
    /// An app that serves requests, such as a web app.
    App,
    /// A job that runs on a schedule.
    Cron,
    Database,
    Cache,
    /// A message queue or broker.
    Queue,
    /// An event stream, or a topic of one.
    Stream,
    /// Object storage.
    Bucket,
    /// A disk an app mounts.
    Volume,
    /// Keys and credentials.
    Secret,
    Generic,
}

/// What a template's instances are to the people who use them.
#[derive(
    Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord,
)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub enum Category {
    /// Apps: what runs code and uses the rest.
    App,
    /// Databases, caches, storage and volumes.
    Data,
    /// Queues, brokers, streams and topics.
    Messaging,
    /// Secrets and configuration.
    Config,
}

/// How the form shows its groups, besides one under another.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub enum Layout {
    /// One group at a time, as the steps of a wizard.
    Wizard,
}

/// How the instance's view shows one output. An output without a hint
/// shows masked; a secret one always does, until revealed.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OutputHint {
    /// Its label, plain text, shown beside its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Its place: outputs show by `order`, then those without one, each by
    /// key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i64>,
    /// Whether its value shows masked until a click; not set, it shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked: Option<bool>,
    /// Whether it has a button that copies its value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub copy: bool,
    /// Whether a value that is an `http` or `https` URL shows as a link.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub link: bool,
}

/// A column of the instance list and of `kubectl get`: a name, and the
/// parameter it shows, as `${params.<path>}`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UiColumn {
    /// The column's name, plain text.
    pub name: String,
    /// The parameter it shows: one expression, `${params.<path>}`.
    pub value: String,
}

impl UiColumn {
    /// The path of the parameter the column shows, `${params.a.b}` as
    /// `["a", "b"]`; none for a value that is anything else.
    pub fn parameter(&self) -> Option<Vec<&str>> {
        let inner = self.value.trim().strip_prefix("${")?.strip_suffix('}')?;
        let path: Vec<&str> = inner.trim().strip_prefix("params.")?.split('.').collect();
        let name = |s: &&str| {
            let mut chars = s.chars();
            chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        path.iter().all(name).then_some(path)
    }

    /// The JSONPath of the parameter it shows in an instance, such as
    /// `.spec.size`.
    pub fn json_path(&self) -> Option<String> {
        self.parameter().map(|p| format!(".spec.{}", p.join(".")))
    }
}

/// The printer columns every generated kind has, which a template's
/// columns may not be named as, besides `Name`.
pub const BUILT_IN_COLUMNS: [&str; 5] = ["Name", "Template", "Version", "Ready", "Age"];

/// A group of the form: a title and the parameters it shows, in order.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UiGroup {
    /// The group's title, plain text.
    pub title: String,
    /// The top-level parameters it shows, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    /// When the group shows: one CEL expression, `${…}`, over `params`.
    /// A hidden group's parameters keep their defaults.
    #[serde(
        rename = "visibleWhen",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub visible_when: Option<String>,
    /// When the group's parameters may be changed: one CEL expression,
    /// `${…}`, over `params`.
    #[serde(
        rename = "enabledWhen",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled_when: Option<String>,
    /// Whether the group shows folded, opened by a click, for parameters
    /// most people leave as they are. The only section of a form never
    /// folds.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

/// How the form shows one parameter.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Widget {
    /// The widget.
    #[serde(rename = "type")]
    pub type_: WidgetType,
    /// For `radio` and `select`: the label of each value of the
    /// parameter's enum, plain text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// For `clusterPicker`: the kind of the objects it picks from:
    /// `StorageClass`, `Secret`, `ConfigMap`, or a kind a template
    /// generates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// For `slider`: the step between two values; 1 without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<f64>))]
    pub step: Option<serde_json::Number>,
    /// When the parameter shows: one CEL expression, `${…}`, over
    /// `params`. A hidden parameter keeps its default.
    #[serde(
        rename = "visibleWhen",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub visible_when: Option<String>,
    /// When the parameter may be changed: one CEL expression, `${…}`, over
    /// `params`.
    #[serde(
        rename = "enabledWhen",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled_when: Option<String>,
}

/// The widgets the form has.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub enum WidgetType {
    /// A line of text, for a string.
    #[default]
    Text,
    /// Several lines of text, for a string.
    Textarea,
    /// A number, for an integer or a number.
    Number,
    /// A slider, for an integer or a number with a minimum and a maximum.
    Slider,
    /// A switch, for a boolean.
    Toggle,
    /// One radio button per value of an enum.
    Radio,
    /// A list of the values of an enum.
    Select,
    /// The objects of one kind in the cluster, for a string.
    ClusterPicker,
}

impl WidgetType {
    /// The widget as a template names it.
    pub fn as_str(self) -> &'static str {
        match self {
            WidgetType::Text => "text",
            WidgetType::Textarea => "textarea",
            WidgetType::Number => "number",
            WidgetType::Slider => "slider",
            WidgetType::Toggle => "toggle",
            WidgetType::Radio => "radio",
            WidgetType::Select => "select",
            WidgetType::ClusterPicker => "clusterPicker",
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
    /// When a provider must write it: only while each of these other keys
    /// has the value given, such as `{authMode: keys}`; always when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub when: BTreeMap<String, String>,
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

/// Whether the `Ready` condition of an object, as JSON, is true.
pub fn is_ready(object: &Value) -> bool {
    object["status"]["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| c["type"] == READY && c["status"] == "True")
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
        listed(status, "outputs")
    }
}

/// The entries of the list `field` of a status, skipping any it cannot
/// read.
fn listed<T: serde::de::DeserializeOwned>(status: &Value, field: &str) -> Vec<T> {
    status[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| serde_json::from_value(o.clone()).ok())
        .collect()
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
        listed(status, "objects")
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

/// What fills one slot of an instance, or one entry of a list slot, as its
/// status lists it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub struct DependencyStatus {
    /// The slot.
    pub slot: String,
    /// The entry's name, in a list slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// The kind of the resource that fills it.
    pub kind: String,
    /// Its name, in the instance's namespace, or in `namespace`.
    pub name: String,
    /// Its namespace, for a resource another namespace grants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// The claim in that namespace that holds the instance's tenant, for a
    /// granted resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<String>,
    /// The Secret in the instance's namespace that the tenant's credentials
    /// are copied to, for a granted resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_secret: Option<String>,
    /// Whether it is ready.
    #[serde(default)]
    pub ready: bool,
}

impl DependencyStatus {
    /// What fills the slots of an instance, as its status lists them,
    /// skipping any entry it cannot read.
    pub fn from_status(status: &Value) -> Vec<DependencyStatus> {
        listed(status, "dependencies")
    }
}

/// A PersistentVolumeClaim an instance renders, as its status lists it.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct VolumeStatus {
    /// The claim's name, in the instance's namespace.
    pub claim: String,
    /// The capacity it requests, such as `10Gi`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested: Option<String>,
    /// The capacity its volume has, once bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<String>,
    /// Its StorageClass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_class: Option<String>,
    /// The PersistentVolume it is bound to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
}

impl VolumeStatus {
    /// The volumes a generated kind's status lists, skipping any entry it
    /// cannot read.
    pub fn from_status(status: &Value) -> Vec<VolumeStatus> {
        listed(status, "volumes")
    }
}

/// A resource that uses another, as the used one's status lists it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
pub struct Consumer {
    /// Its kind.
    pub kind: String,
    /// Its name.
    pub name: String,
    /// Its namespace, for a consumer in another namespace, through a claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
}

/// A claim on a shared resource, as the resource's status lists it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClaimEntry {
    /// The claim's name, in the resource's namespace.
    pub name: String,
    /// The consumer it holds a tenant for.
    pub consumer: Consumer,
    /// Whether its tenant is ready.
    #[serde(default)]
    pub ready: bool,
}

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
/// its outputs (the values of those that are not secret), the resources
/// that use it, its volumes and the claims on it.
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
            "dependencies": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["slot", "kind", "name", "ready"],
                    "properties": {
                        "slot": {"type": "string"},
                        "entry": {"type": "string"},
                        "kind": {"type": "string"},
                        "name": {"type": "string"},
                        "namespace": {"type": "string"},
                        "claim": {"type": "string"},
                        "bindingSecret": {"type": "string"},
                        "ready": {"type": "boolean"},
                    },
                },
            },
            "volumes": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["claim"],
                    "properties": {
                        "claim": {"type": "string"},
                        "requested": {"type": "string"},
                        "capacity": {"type": "string"},
                        "storageClass": {"type": "string"},
                        "volume": {"type": "string"},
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
            "claims": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["name", "consumer", "ready"],
                    "properties": {
                        "name": {"type": "string"},
                        "consumer": {
                            "type": "object",
                            "required": ["kind", "name"],
                            "properties": {
                                "kind": {"type": "string"},
                                "name": {"type": "string"},
                                "namespace": {"type": "string"},
                            },
                        },
                        "ready": {"type": "boolean"},
                    },
                },
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, LabelSelectorRequirement};
    use kube::CustomResourceExt;

    #[test]
    fn a_resource_is_ready_by_its_ready_condition() {
        let object = |status: &str| serde_json::json!({"status": {"conditions": [{"type": "Ready", "status": status}]}});
        assert!(is_ready(&object("True")));
        assert!(!is_ready(&object("False")));
        assert!(!is_ready(&serde_json::json!({})));
    }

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
    fn a_contract_key_is_required_always_or_when_other_keys_have_a_value() {
        let contract: ContractSpec = serde_json::from_value(serde_json::json!({
            "keys": [
                {"name": "authMode"},
                {"name": "accessKeyId", "secret": true, "when": {"authMode": "keys"}},
            ],
        }))
        .expect("a contract");
        assert!(contract.keys[0].when.is_empty());
        assert_eq!(contract.keys[1].when["authMode"], "keys");
        let back = serde_json::to_value(&contract).expect("json");
        assert!(back["keys"][0].get("when").is_none(), "{back}");
    }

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
