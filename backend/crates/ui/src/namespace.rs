//! What a namespace's page shows: its instances, their canvas and where its
//! nodes stand.

use serde::Serialize;
use utoipa::ToSchema;

use crate::instances::Instance;

/// What the instance list shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Instances {
    pub namespace: String,
    /// The namespaces the picker offers: every namespace, when the person
    /// may list them, else none.
    pub namespaces: Vec<String>,
    pub instances: Vec<Instance>,
    /// The instances as a graph: what each uses, and what fills its slots
    /// from other namespaces.
    pub canvas: crate::canvas::Canvas,
    /// Where the canvas's nodes were placed by hand, and whether the
    /// person may save where they place them.
    pub layout: crate::layout::CanvasLayout,
    /// The permissions the person lacks to see some kinds here, such as
    /// `list stores.templates.example.com in shop`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
}
