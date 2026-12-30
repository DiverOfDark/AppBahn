//! Storage: what deleting an instance does to its data by default.
//!
//! The PersistentVolumeClaims a template renders are its instance's own. A
//! stateful template, one that renders them or declares `restoreFrom`, keeps
//! an instance's data when it is deleted unless its `deletionPolicy` says
//! `Delete`. The volumes an operator creates
//! for an instance are the operator's: the template maps its parameters,
//! `deletionPolicy` among them, into the operator's object, and declares what
//! those parameters may become, such as a size that only grows, as
//! validation rules the API server enforces.

use appbahn_api::{DELETE, RETAIN, ResourceTemplateSpec};

use crate::path::at;
use crate::rejection::{Rejection, reason};

/// The `deletionPolicy` an instance of the template has when it names
/// none: the first of the policies the template lists, else `Retain` for a
/// stateful template, else `Delete`.
pub fn deletion_policy(template: &ResourceTemplateSpec) -> &'static str {
    match template.deletion_policies.first() {
        Some(policy) => policy.as_str(),
        None if template.stateful() => RETAIN,
        None => DELETE,
    }
}

/// Checks `deletionPolicies`: each policy is listed once.
pub(crate) fn check(template: &ResourceTemplateSpec) -> Result<(), Rejection> {
    for (i, policy) in template.deletion_policies.iter().enumerate() {
        if template.deletion_policies[..i].contains(policy) {
            return Err(Rejection::new(
                reason::INVALID_DELETION_POLICIES,
                format!("deletionPolicies lists {:?} twice", policy.as_str()),
            )
            .at(at!["deletionPolicies", i]));
        }
    }
    Ok(())
}

/// The deletion policies an instance of the template may have: those it
/// lists, else both.
pub fn deletion_policies(template: &ResourceTemplateSpec) -> Vec<&'static str> {
    match template.deletion_policies.is_empty() {
        true => vec![DELETE, RETAIN],
        false => template
            .deletion_policies
            .iter()
            .map(|p| p.as_str())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn template(manifests: Value, restore_from: Value) -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Db", "plural": "dbs", "version": "v1"},
            "templateVersion": "1.0.0",
            "parameters": {"type": "object"},
            "manifests": manifests,
            "restoreFrom": restore_from,
        }))
        .expect("a template")
    }

    #[test]
    fn a_template_that_lists_its_policies_defaults_to_the_first_and_allows_only_those() {
        let cluster = json!([{"id": "db", "template": {
            "apiVersion": "postgresql.cnpg.io/v1", "kind": "Cluster",
            "metadata": {"name": "${resource.metadata.name}"},
        }}]);
        let mut retains = template(cluster.clone(), json!([]));
        retains.deletion_policies = vec![appbahn_api::DeletionPolicy::Retain];
        assert_eq!(deletion_policy(&retains), "Retain");
        assert_eq!(deletion_policies(&retains), ["Retain"]);
        let schema = crate::spec_schema(&json!({"type": "object"}), &retains);
        assert_eq!(
            schema["properties"]["deletionPolicy"],
            json!({
                "type": "string",
                "enum": ["Retain"],
                "default": "Retain",
                "description": "What deleting the instance does to its data: Retain keeps it, Delete deletes it.",
            })
        );

        let mut both = template(cluster.clone(), json!([]));
        both.deletion_policies = vec![
            appbahn_api::DeletionPolicy::Retain,
            appbahn_api::DeletionPolicy::Delete,
        ];
        assert_eq!(deletion_policy(&both), "Retain");
        assert_eq!(deletion_policies(&both), ["Retain", "Delete"]);

        let none = template(cluster.clone(), json!([]));
        assert_eq!(deletion_policy(&none), "Delete");
        assert_eq!(deletion_policies(&none), ["Delete", "Retain"]);

        let mut twice = template(cluster, json!([]));
        twice.deletion_policies = vec![
            appbahn_api::DeletionPolicy::Retain,
            appbahn_api::DeletionPolicy::Retain,
        ];
        let rejected = check(&twice).expect_err("a policy listed twice");
        assert_eq!(rejected.reason, reason::INVALID_DELETION_POLICIES);
    }

    #[test]
    fn a_template_that_renders_a_claim_retains_its_data_by_default() {
        let pvc = json!([{"id": "data", "template": {
            "apiVersion": "v1", "kind": "PersistentVolumeClaim", "metadata": {"name": "data"},
        }}]);
        let cluster = json!([{"id": "db", "template": {
            "apiVersion": "postgresql.cnpg.io/v1", "kind": "Cluster",
            "metadata": {"name": "${resource.metadata.name}"},
        }}]);
        assert_eq!(deletion_policy(&template(pvc, json!([]))), "Retain");
        assert_eq!(
            deletion_policy(&template(cluster.clone(), json!([]))),
            "Delete"
        );
        assert_eq!(
            deletion_policy(&template(cluster, json!(["backup"]))),
            "Retain"
        );
    }
}
