//! What an instance's status says, as the UI shows it: its state, its
//! conditions and what fills its slots.

use serde::Serialize;
use utoipa::ToSchema;

/// A resource an instance uses: what fills one of its slots, or one entry
/// of a list slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Dependency {
    /// The slot.
    pub slot: String,
    /// The entry's name, in a list slot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    pub kind: String,
    pub name: String,
    /// Its namespace, for a resource another namespace grants.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Its kind's CRD name, `<plural>.<group>`, when a template generates
    /// the kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crd: Option<String>,
    /// Whether it is ready, and for a granted resource, the instance's
    /// tenant of it too.
    pub ready: bool,
    /// Whether the person may read it, so its own view opens.
    pub readable: bool,
}

/// A condition of an instance's status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Condition {
    #[serde(rename = "type")]
    pub type_: String,
    pub status: String,
    pub reason: String,
    pub message: String,
    pub last_transition_time: String,
}

/// Where an instance is, from its conditions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = InstanceState)]
pub enum State {
    /// `Ready` is true.
    Ready,
    /// Its objects are applied; `Ready` does not hold yet.
    Rendered,
    /// A manifest waits for a value that does not exist yet, a CRD its
    /// template requires is not installed, or its first render waits for
    /// what fills its slots.
    Waiting,
    /// Rendering or applying failed.
    Failed,
    /// The controller has not reported on its current generation yet.
    Pending,
}
