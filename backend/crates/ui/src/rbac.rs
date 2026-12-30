//! The UI's own identity in the cluster: a ServiceAccount that reads
//! namespaces, templates, CRDs, the instances of generated kinds, the grants
//! and claims that share them, the workloads they render or own, with the
//! ReplicaSets and the kinds templates observe between them, and
//! cert-manager's Certificates, and the events of all of them, the projects
//! and the PersistentVolumes, and each namespace's saved canvas layout, by
//! its name alone, and asks the cluster what a person may do.
//! It never reads Secrets and changes nothing; every change runs as the
//! signed-in person.

use appbahn_api::{AGGREGATE_TO_UI, GROUP, MANAGED_BY};
use serde_json::{Value, json};

use crate::workloads::{CERTIFICATE, KINDS, WALKED};

/// The namespace the UI runs in unless told otherwise.
pub const NAMESPACE: &str = "appbahn-system";

/// The name of the ServiceAccount, its ClusterRole and their binding.
pub const NAME: &str = "appbahn-ui";

/// The ClusterRole that aggregates the reading role of every generated kind,
/// and the controller's role that reads the kinds templates observe.
pub const KINDS_ROLE: &str = "appbahn-ui-kinds";

/// The ServiceAccount in `namespace`, its two ClusterRoles and the bindings
/// between them.
pub fn manifests(namespace: &str) -> Vec<Value> {
    let labels = json!({MANAGED_BY: "appbahn-ui"});
    let binding = |role: &str| {
        json!({
            "apiVersion": "rbac.authorization.k8s.io/v1",
            "kind": "ClusterRoleBinding",
            "metadata": {"name": role, "labels": labels},
            "roleRef": {"apiGroup": "rbac.authorization.k8s.io", "kind": "ClusterRole", "name": role},
            "subjects": [{"kind": "ServiceAccount", "name": NAME, "namespace": namespace}],
        })
    };
    let mut rules = vec![
        json!({"apiGroups": [GROUP], "resources": ["resourcetemplates", "resourcegrants", "resourceclaims", "projects"], "verbs": ["get", "list", "watch"]}),
    ];
    // The workloads the instance view shows, by group, the kinds between
    // them and the Certificates of their Ingresses.
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    let kinds = KINDS
        .iter()
        .map(|s| (s.group, s.plural))
        .chain(WALKED.iter().map(|&(group, _, _, plural)| (group, plural)));
    for (group, plural) in kinds {
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, plurals)) => plurals.push(plural),
            None => groups.push((group, vec![plural])),
        }
    }
    groups.push((CERTIFICATE.0, vec![CERTIFICATE.3]));
    for (group, plurals) in groups {
        rules.push(
            json!({"apiGroups": [group], "resources": plurals, "verbs": ["get", "list", "watch"]}),
        );
    }
    rules.extend([
        json!({"apiGroups": [""], "resources": ["namespaces", "events", "persistentvolumes", "resourcequotas", "limitranges"], "verbs": ["get", "list", "watch"]}),
        // The canvas's layout, by name: no other ConfigMap. A list or watch
        // passes this rule only with the name as its field selector.
        json!({"apiGroups": [""], "resources": ["configmaps"], "resourceNames": [crate::layout::NAME], "verbs": ["get", "list", "watch"]}),
        json!({"apiGroups": ["apiextensions.k8s.io"], "resources": ["customresourcedefinitions"], "verbs": ["get", "list", "watch"]}),
        json!({"apiGroups": ["authorization.k8s.io"], "resources": ["subjectaccessreviews"], "verbs": ["create"]}),
    ]);
    vec![
        json!({
            "apiVersion": "v1",
            "kind": "ServiceAccount",
            "metadata": {"name": NAME, "namespace": namespace, "labels": labels},
        }),
        json!({
            "apiVersion": "rbac.authorization.k8s.io/v1",
            "kind": "ClusterRole",
            "metadata": {"name": NAME, "labels": labels},
            "rules": rules,
        }),
        json!({
            "apiVersion": "rbac.authorization.k8s.io/v1",
            "kind": "ClusterRole",
            "metadata": {"name": KINDS_ROLE, "labels": labels},
            "aggregationRule": {"clusterRoleSelectors": [
                {"matchLabels": {AGGREGATE_TO_UI: "true"}},
            ]},
        }),
        binding(NAME),
        binding(KINDS_ROLE),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_account_reads_templates_and_kinds_and_never_secrets() {
        let objects = manifests("ops");
        let rules: Vec<&Value> = objects
            .iter()
            .filter(|o| o["kind"] == "ClusterRole")
            .filter_map(|o| o["rules"].as_array())
            .flatten()
            .collect();
        for rule in &rules {
            let resources = rule["resources"].as_array().expect("resources");
            assert!(
                !resources.iter().any(|r| r == "secrets" || r == "*"),
                "{rule}"
            );
            let verbs = rule["verbs"].as_array().expect("verbs");
            let writes = verbs
                .iter()
                .filter(|v| !matches!(v.as_str(), Some("get" | "list" | "watch")))
                .count();
            if resources.iter().any(|r| r == "subjectaccessreviews") {
                assert_eq!(verbs, &[json!("create")]);
            } else {
                assert_eq!(writes, 0, "{rule}");
            }
        }
        let kinds = objects
            .iter()
            .find(|o| o["metadata"]["name"] == KINDS_ROLE)
            .expect("the kinds role");
        assert_eq!(
            kinds["aggregationRule"]["clusterRoleSelectors"][0]["matchLabels"][AGGREGATE_TO_UI],
            "true"
        );
        let subjects: Vec<&Value> = objects
            .iter()
            .filter(|o| o["kind"] == "ClusterRoleBinding")
            .map(|o| &o["subjects"][0])
            .collect();
        assert_eq!(subjects.len(), 2);
        assert!(
            subjects
                .iter()
                .all(|s| s["namespace"] == "ops" && s["name"] == NAME)
        );
    }

    #[test]
    fn the_service_account_reads_configmaps_by_the_layout_s_name_only() {
        let objects = manifests("ops");
        let rules: Vec<&Value> = objects
            .iter()
            .filter(|o| o["kind"] == "ClusterRole")
            .filter_map(|o| o["rules"].as_array())
            .flatten()
            .filter(|r| {
                r["resources"]
                    .as_array()
                    .is_some_and(|r| r.contains(&json!("configmaps")))
            })
            .collect();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0]["resourceNames"], json!([crate::layout::NAME]));
        assert_eq!(rules[0]["verbs"], json!(["get", "list", "watch"]));
    }
}
