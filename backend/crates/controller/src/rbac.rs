//! The built-in roles and the rules each generated kind adds to them.
//!
//! The built-in `viewer`, `developer` and `maintainer` ClusterRoles hold no
//! rules of their own: they aggregate every ClusterRole labelled for them.
//! Each generated kind gets two such ClusterRoles, one to read its instances
//! and one to change them, so a binding to a built-in role made before a kind
//! existed covers that kind as soon as it is generated. The reading role also
//! joins the UI's read-only role, as do the roles that read the kinds
//! templates observe and render. Two more roles let the built-in roles read
//! each namespace's canvas layout, and developers and maintainers change it:
//! that one ConfigMap, by its name.

use std::collections::{BTreeMap, BTreeSet};

use appbahn_api::{AGGREGATE_TO_UI, CANVAS_LAYOUT, CrdIdentity, MANAGED_BY, MANAGER};
use k8s_openapi::api::rbac::v1::ClusterRole;
use serde_json::{Value, json};

use appbahn_template::objects::labels;

/// The built-in roles, from least to most access.
pub const BUILT_IN: [&str; 3] = ["viewer", "developer", "maintainer"];

/// The label that aggregates a ClusterRole into the built-in role `role`.
pub fn aggregate_label(role: &str) -> String {
    format!("rbac.appbahn.cloud/aggregate-to-{role}")
}

/// The three built-in ClusterRoles, each aggregating the rules labelled for
/// it.
pub fn built_in() -> Vec<ClusterRole> {
    BUILT_IN
        .iter()
        .map(|role| {
            cluster_role(json!({
                "metadata": {
                    "name": role,
                    "labels": {MANAGED_BY: MANAGER},
                },
                "aggregationRule": {"clusterRoleSelectors": [
                    {"matchLabels": {aggregate_label(role): "true"}},
                ]},
            }))
        })
        .collect()
}

/// The two ClusterRoles of the canvas layout: reading the ConfigMap, for
/// all three built-in roles, and changing it, for `developer` and
/// `maintainer`; that ConfigMap alone, by its name.
pub fn canvas_layout() -> Vec<ClusterRole> {
    let role = |suffix: &str, roles: &[&str], verbs: &[&str]| {
        let mut meta_labels = json!({MANAGED_BY: MANAGER});
        for r in roles {
            meta_labels[aggregate_label(r)] = json!("true");
        }
        cluster_role(json!({
            "metadata": {
                "name": format!("appbahn:canvas-layout:{suffix}"),
                "labels": meta_labels,
            },
            "rules": [{
                "apiGroups": [""],
                "resources": ["configmaps"],
                "resourceNames": [CANVAS_LAYOUT],
                "verbs": verbs,
            }],
        }))
    };
    vec![
        role("view", &BUILT_IN, &["get", "list", "watch"]),
        role("edit", &["developer", "maintainer"], &["patch", "update"]),
    ]
}

/// The ClusterRole that lets all three built-in roles read the quotas and
/// limits of their namespaces, which the canvas shows with their usage.
pub fn quotas() -> ClusterRole {
    let mut meta_labels = json!({MANAGED_BY: MANAGER});
    for r in BUILT_IN {
        meta_labels[aggregate_label(r)] = json!("true");
    }
    cluster_role(json!({
        "metadata": {"name": "appbahn:quotas:view", "labels": meta_labels},
        "rules": [{
            "apiGroups": [""],
            "resources": ["resourcequotas", "limitranges"],
            "verbs": ["get", "list", "watch"],
        }],
    }))
}

/// The two ClusterRoles of a generated kind: reading its instances, for all
/// three built-in roles and the UI, and changing them, for `developer` and
/// `maintainer`.
pub fn for_kind(template: &str, crd: &CrdIdentity) -> Vec<ClusterRole> {
    let rule = |verbs: &[&str]| {
        json!([{
            "apiGroups": [crd.group],
            "resources": [crd.plural],
            "verbs": verbs,
        }])
    };
    let role = |suffix: &str, roles: &[&str], rules: Value| {
        let mut meta_labels = labels(template);
        for r in roles {
            meta_labels[aggregate_label(r)] = json!("true");
        }
        if suffix == "view" {
            meta_labels[AGGREGATE_TO_UI] = json!("true");
        }
        cluster_role(json!({
            "metadata": {
                "name": format!("appbahn:{}:{suffix}", crd.crd_name()),
                "labels": meta_labels,
            },
            "rules": rules,
        }))
    };
    vec![
        role("view", &BUILT_IN, rule(&["get", "list", "watch"])),
        role(
            "edit",
            &["developer", "maintainer"],
            rule(&["create", "update", "patch", "delete", "deletecollection"]),
        ),
    ]
}

/// The ClusterRole `name` that reads the kinds templates observe or render,
/// given as their plurals by group, and nothing else; it joins the UI's
/// read-only role.
pub fn ui_reads(name: &str, plurals: &BTreeMap<String, BTreeSet<String>>) -> ClusterRole {
    let rules: Vec<Value> = plurals
        .iter()
        .map(|(group, plurals)| {
            json!({
                "apiGroups": [group],
                "resources": plurals,
                "verbs": ["get", "list", "watch"],
            })
        })
        .collect();
    cluster_role(json!({
        "metadata": {
            "name": name,
            "labels": {MANAGED_BY: MANAGER, AGGREGATE_TO_UI: "true"},
        },
        "rules": rules,
    }))
}

fn cluster_role(mut value: Value) -> ClusterRole {
    value["apiVersion"] = json!("rbac.authorization.k8s.io/v1");
    value["kind"] = json!("ClusterRole");
    serde_json::from_value(value).expect("the role matches the ClusterRole type")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_roles_only_aggregate() {
        let roles = built_in();
        let names: Vec<_> = roles
            .iter()
            .filter_map(|r| r.metadata.name.as_deref())
            .collect();
        assert_eq!(names, BUILT_IN);
        for role in &roles {
            assert!(role.rules.is_none());
            let selectors = &role
                .aggregation_rule
                .as_ref()
                .expect("aggregation")
                .cluster_role_selectors;
            assert_eq!(selectors.as_ref().map(Vec::len), Some(1));
        }
    }

    #[test]
    fn every_built_in_role_reads_quotas_and_limits() {
        let role = quotas();
        let labels = role.metadata.labels.clone().unwrap_or_default();
        for r in BUILT_IN {
            assert_eq!(labels[&aggregate_label(r)], "true");
        }
        let rules = role.rules.expect("rules");
        assert_eq!(
            rules[0].resources,
            Some(vec!["resourcequotas".to_owned(), "limitranges".to_owned()])
        );
        assert_eq!(rules[0].verbs, ["get", "list", "watch"]);
    }

    #[test]
    fn the_canvas_layout_is_readable_by_all_and_changeable_by_developers_and_maintainers() {
        let roles = canvas_layout();
        let to = |role: &ClusterRole| -> Vec<String> {
            let labels = role.metadata.labels.clone().unwrap_or_default();
            BUILT_IN
                .iter()
                .filter(|r| labels.get(&aggregate_label(r)).map(String::as_str) == Some("true"))
                .map(|r| (*r).to_owned())
                .collect()
        };
        assert_eq!(to(&roles[0]), BUILT_IN);
        assert_eq!(to(&roles[1]), ["developer", "maintainer"]);
        for role in &roles {
            for rule in role.rules.as_ref().expect("rules") {
                assert_eq!(rule.resources, Some(vec!["configmaps".to_owned()]));
                assert_eq!(rule.resource_names, Some(vec![CANVAS_LAYOUT.to_owned()]));
            }
        }
        assert_eq!(
            roles[1].rules.as_ref().expect("rules")[0].verbs,
            ["patch", "update"]
        );
    }

    #[test]
    fn a_kind_is_readable_by_all_and_changeable_by_developers_and_maintainers() {
        let crd = CrdIdentity {
            group: "templates.appbahn.cloud".into(),
            kind: "Store".into(),
            plural: "stores".into(),
            version: "v1".into(),
        };
        let roles = for_kind("store", &crd);
        let aggregated = |role: &ClusterRole| -> Vec<String> {
            let labels = role.metadata.labels.clone().unwrap_or_default();
            BUILT_IN
                .iter()
                .filter(|r| labels.get(&aggregate_label(r)).map(String::as_str) == Some("true"))
                .map(|r| (*r).to_owned())
                .collect()
        };
        assert_eq!(
            roles[0].metadata.name.as_deref(),
            Some("appbahn:stores.templates.appbahn.cloud:view")
        );
        assert_eq!(aggregated(&roles[0]), BUILT_IN);
        assert_eq!(aggregated(&roles[1]), ["developer", "maintainer"]);
        let to_ui = |role: &ClusterRole| {
            role.metadata
                .labels
                .as_ref()
                .is_some_and(|l| l.get(AGGREGATE_TO_UI).map(String::as_str) == Some("true"))
        };
        assert!(to_ui(&roles[0]));
        assert!(!to_ui(&roles[1]));
        let rule = &roles[1].rules.as_ref().expect("rules")[0];
        assert_eq!(rule.resources, Some(vec!["stores".to_owned()]));
        assert!(rule.verbs.contains(&"delete".to_owned()));
    }
}
