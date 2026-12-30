//! Why a template is refused: the fault, its reason and where it is.

use std::fmt;

use crate::path::Step;

/// Why a template was not accepted: the `reason` of its `Accepted=False`
/// condition, a message naming the fault, and where in the template it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejection {
    /// A CamelCase reason, such as `ReservedParameter`.
    pub reason: &'static str,
    /// What is wrong and where.
    pub message: String,
    /// The path to the fault from the template's `spec`, such as
    /// `manifests[0].template.data.size`; empty for the whole template.
    pub at: Vec<Step>,
}

impl Rejection {
    /// A rejection of the whole template.
    pub fn new(reason: &'static str, message: impl Into<String>) -> Rejection {
        Rejection {
            reason,
            message: message.into(),
            at: Vec::new(),
        }
    }

    /// The same rejection, at `at` from the template's `spec`.
    #[must_use]
    pub fn at(mut self, at: Vec<Step>) -> Rejection {
        self.at = at;
        self
    }

    /// The same rejection, with `prefix` before the path it has.
    #[must_use]
    pub fn within(mut self, prefix: &[Step]) -> Rejection {
        let mut at = prefix.to_vec();
        at.append(&mut self.at);
        self.at = at;
        self
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.reason, self.message)
    }
}

impl std::error::Error for Rejection {}

/// The reasons a check gives.
pub mod reason {
    /// The group, kind, plural or version is malformed.
    pub const INVALID_CRD: &str = "InvalidCRD";
    /// The parameter schema is not a structural OpenAPI v3 schema.
    pub const INVALID_SCHEMA: &str = "InvalidSchema";
    /// A parameter has the name of a field the platform reserves.
    pub const RESERVED_PARAMETER: &str = "ReservedParameter";
    /// A manifest has no usable id, or is not an object with a kind.
    pub const INVALID_MANIFEST: &str = "InvalidManifest";
    /// An expression names a manifest id no manifest has.
    pub const UNKNOWN_MANIFEST: &str = "UnknownManifest";
    /// An expression does not parse or does not type-check.
    pub const INVALID_EXPRESSION: &str = "InvalidExpression";
    /// An expression calls a function the template language does not have.
    pub const UNKNOWN_FUNCTION: &str = "UnknownFunction";
    /// Manifests read each other in a cycle, so none can be applied first.
    pub const REFERENCE_CYCLE: &str = "ReferenceCycle";
    /// A manifest's `forEach` or `key` is wrong: a list read from another
    /// object, a `forEach` without a `key`, or `each` outside a `forEach`.
    pub const INVALID_FOR_EACH: &str = "InvalidForEach";
    /// An output's key cannot be a Secret's key.
    pub const INVALID_OUTPUT: &str = "InvalidOutput";
    /// A condition's type is malformed or the controller's own, or its
    /// expression does not give text.
    pub const INVALID_CONDITION: &str = "InvalidCondition";
    /// A `provides` entry is not `<name>/<version>`, or two share a name.
    pub const INVALID_CONTRACT: &str = "InvalidContract";
    /// The template provides a contract no `Contract` object defines.
    pub const UNKNOWN_CONTRACT: &str = "UnknownContract";
    /// The template provides a contract but has no output for one of its
    /// keys.
    pub const MISSING_OUTPUT: &str = "MissingOutput";
    /// A secret value lands outside a Secret: in a ConfigMap, an annotation
    /// or a spec, or a secret output reads a value kept outside one.
    pub const SECRET_OUTSIDE_SECRET: &str = "SecretOutsideSecret";
    /// An entry of `requiredCRDs` is malformed, listed twice, or names the
    /// template's own kind.
    pub const INVALID_REQUIREMENT: &str = "InvalidRequirement";
    /// A slot's name or contract is malformed.
    pub const INVALID_SLOT: &str = "InvalidSlot";
    /// An expression reads an output key the slot's contract does not
    /// define.
    pub const UNKNOWN_OUTPUT: &str = "UnknownOutput";
    /// A manifest's `includeWhen` is not one `bool` expression over the
    /// instance's own spec and its slots, or another expression reads a
    /// manifest with `includeWhen`.
    pub const INVALID_INCLUDE_WHEN: &str = "InvalidIncludeWhen";
    /// `restoreFrom` names a path that is not `volume`, `snapshot` or
    /// `backup`, names one twice, or names `backup` without a slot
    /// `backup` to restore from.
    pub const INVALID_RESTORE_FROM: &str = "InvalidRestoreFrom";
    /// `deletionPolicies` names a policy twice.
    pub const INVALID_DELETION_POLICIES: &str = "InvalidDeletionPolicies";
    /// A UI hint names no parameter, a widget that does not exist, or a
    /// widget that does not fit its parameter's type.
    pub const INVALID_HINTS: &str = "InvalidHints";
    /// An entry of `observes` is not `<group>/<Kind>`, is listed twice, or
    /// names a kind the UI may not read: one of the core group, such as
    /// `Secret`, or of RBAC.
    pub const INVALID_OBSERVES: &str = "InvalidObserves";
}
