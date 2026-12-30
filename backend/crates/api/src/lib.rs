//! The kinds of AppBahn's own API, in the group `appbahn.cloud`, and the
//! status every kind generated from a template shares.
//!
//! A [`ResourceTemplate`] defines a template. Applying one generates a
//! namespaced CRD whose instances developers create; the template's
//! conditions say whether it was accepted, and why not, and whether the
//! operator CRDs it requires are installed. A [`Contract`]
//! names the outputs a template that provides it must write. A [`Project`]
//! lists its environments, each a namespace the controller labels.
//!
//! One module per kind, all re-exported from here: `template` (with `hints`,
//! its `ui`), `contract`, `sharing` (grants and claims), `project`, and
//! `instance`, what every generated kind shares.

mod contract;
mod hints;
mod instance;
mod project;
mod sharing;
mod template;

pub use contract::*;
pub use hints::*;
pub use instance::*;
pub use project::*;
pub use sharing::*;
pub use template::*;

/// The group of AppBahn's own kinds.
pub const GROUP: &str = "appbahn.cloud";

/// The field manager of every object AppBahn writes.
pub const FIELD_MANAGER: &str = "appbahn";

/// The label marking the objects AppBahn manages, with the value [`MANAGER`].
pub const MANAGED_BY: &str = "app.kubernetes.io/managed-by";

/// The value of the managed-by label on every object AppBahn generates.
pub const MANAGER: &str = "appbahn";

/// The CRD category every generated kind joins: `kubectl get appbahn` lists
/// the instances of every template.
pub const CATEGORY: &str = "appbahn";

/// The ConfigMap of each namespace that holds where its canvas's nodes
/// stand, written by people with their own RBAC.
pub const CANVAS_LAYOUT: &str = "appbahn-canvas-layout";

/// The label that adds a ClusterRole's rules to the UI's read-only role: the
/// controller puts it on the role that reads each generated kind, so the UI's
/// shared cache can follow every kind and nothing else.
pub const AGGREGATE_TO_UI: &str = "rbac.appbahn.cloud/aggregate-to-ui";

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

/// An object of any shape, kept as written.
pub(crate) fn any_object(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "x-kubernetes-preserve-unknown-fields": true,
    })
}
