//! How the web UI shows a template and its instances: a template's `ui`.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
