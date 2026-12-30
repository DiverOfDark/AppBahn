//! The conditions the reconcilers read and write: an instance's condition as
//! its status holds it, and whether a template is accepted.

use appbahn_api::{ACCEPTED, ResourceTemplate};

/// A condition as the instance's status holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct State {
    pub(crate) status: &'static str,
    pub(crate) reason: &'static str,
    pub(crate) message: String,
}

impl State {
    pub(crate) fn new(
        status: &'static str,
        reason: &'static str,
        message: impl Into<String>,
    ) -> State {
        State {
            status,
            reason,
            message: message.into(),
        }
    }
}

/// Whether the template's current generation is accepted.
pub(crate) fn accepted(template: &ResourceTemplate) -> bool {
    template.status.as_ref().is_some_and(|s| {
        s.conditions.iter().any(|c| {
            c.type_ == ACCEPTED
                && c.status == "True"
                && c.observed_generation == template.metadata.generation
        })
    })
}
