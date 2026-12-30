//! The quotas and limits of an environment's namespace, as the canvas's
//! toolbar shows them: every ResourceQuota with how much of each resource
//! is used, fullest first, and every LimitRange's defaults and bounds.
//! Read-only; those the project sets come first and say so.

use std::sync::Arc;

use appbahn_api::{MANAGED_BY, MANAGER, PROJECT_LABEL, QUOTA};
use k8s_openapi::api::core::v1::{LimitRange, ResourceQuota};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use kube::ResourceExt;
use serde::Serialize;
use std::collections::BTreeMap;
use utoipa::ToSchema;

use crate::access::Question;

/// The quotas and limits of a namespace, as far as the person may list them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Quotas {
    /// Its ResourceQuotas: the project's first, then by name.
    pub quotas: Vec<Quota>,
    /// Its LimitRanges: the project's first, then by name.
    pub limits: Vec<Limits>,
    /// The permissions the person lacks to see them, such as `list
    /// resourcequotas in shop-dev`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
}

impl Quotas {
    /// Whether there is nothing to show.
    pub fn is_empty(&self) -> bool {
        self.quotas.is_empty() && self.limits.is_empty() && self.denied.is_empty()
    }
}

/// A ResourceQuota and what is used of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub name: String,
    /// Whether the project sets it, rather than someone else.
    pub project: bool,
    /// Each resource it limits, fullest first.
    pub resources: Vec<Usage>,
}

/// How much of one resource a quota allows and is used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// The resource, such as `requests.memory` or `pods`.
    pub resource: String,
    /// How much is used, as Kubernetes counts it, such as `352Mi`; `0`
    /// before it has counted.
    pub used: String,
    /// How much the quota allows, such as `8Gi`.
    pub hard: String,
    /// How much of it is used, in percent, rounded down; above 100 when the
    /// quota was lowered below what runs.
    pub percent: u32,
}

/// A LimitRange.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub name: String,
    /// Whether the project sets it, rather than someone else.
    pub project: bool,
    /// One row per kind of object and resource, in its order.
    pub items: Vec<Limit>,
}

/// What a LimitRange says of one resource of one kind of object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    /// The kind of object, such as `Container`.
    pub of: String,
    /// The resource, such as `memory`.
    pub resource: String,
    /// What a container that requests none requests.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_request: Option<String>,
    /// The limit of a container that sets none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_limit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<String>,
}

/// The question that decides whether a person sees a namespace's quotas.
pub fn quota_question(namespace: &str) -> Question {
    Question::object("list", "", "resourcequotas", namespace, "")
}

/// The question that decides whether a person sees a namespace's limits.
pub fn limits_question(namespace: &str) -> Question {
    Question::object("list", "", "limitranges", namespace, "")
}

/// Whether the project sets the object: the controller's, by its name and
/// labels.
fn set_by_project(name: &str, labels: &BTreeMap<String, String>) -> bool {
    name == QUOTA
        && labels.get(MANAGED_BY).map(String::as_str) == Some(MANAGER)
        && labels.contains_key(PROJECT_LABEL)
}

/// The quotas of `namespace` among `all`.
pub fn quotas(namespace: &str, all: &[Arc<ResourceQuota>]) -> Vec<Quota> {
    let mut found: Vec<Quota> = all
        .iter()
        .filter(|q| q.namespace().as_deref() == Some(namespace))
        .map(|q| {
            let status = q.status.clone().unwrap_or_default();
            let hard = status
                .hard
                .or_else(|| q.spec.as_ref().and_then(|s| s.hard.clone()))
                .unwrap_or_default();
            let used = status.used.unwrap_or_default();
            let mut resources: Vec<Usage> = hard
                .iter()
                .map(|(resource, hard)| {
                    let used = used
                        .get(resource)
                        .cloned()
                        .unwrap_or_else(|| Quantity("0".to_owned()));
                    Usage {
                        resource: resource.clone(),
                        percent: percent(&used, hard),
                        used: used.0,
                        hard: hard.0.clone(),
                    }
                })
                .collect();
            resources.sort_by(|a, b| {
                b.percent
                    .cmp(&a.percent)
                    .then_with(|| a.resource.cmp(&b.resource))
            });
            let name = q.name_any();
            Quota {
                project: set_by_project(&name, q.labels()),
                name,
                resources,
            }
        })
        .collect();
    found.sort_by(|a, b| b.project.cmp(&a.project).then_with(|| a.name.cmp(&b.name)));
    found
}

/// The limits of `namespace` among `all`.
pub fn limits(namespace: &str, all: &[Arc<LimitRange>]) -> Vec<Limits> {
    let text = |m: &Option<BTreeMap<String, Quantity>>, resource: &str| {
        m.as_ref()
            .and_then(|m| m.get(resource))
            .map(|q| q.0.clone())
    };
    let mut found: Vec<Limits> = all
        .iter()
        .filter(|l| l.namespace().as_deref() == Some(namespace))
        .map(|l| {
            let mut items = Vec::new();
            for item in l.spec.iter().flat_map(|s| &s.limits) {
                let mut resources: Vec<&String> =
                    [&item.default_request, &item.default, &item.min, &item.max]
                        .into_iter()
                        .flatten()
                        .flat_map(BTreeMap::keys)
                        .collect();
                resources.sort();
                resources.dedup();
                items.extend(resources.into_iter().map(|resource| Limit {
                    of: item.type_.clone(),
                    resource: resource.clone(),
                    default_request: text(&item.default_request, resource),
                    default_limit: text(&item.default, resource),
                    min: text(&item.min, resource),
                    max: text(&item.max, resource),
                }));
            }
            let name = l.name_any();
            Limits {
                project: set_by_project(&name, l.labels()),
                name,
                items,
            }
        })
        .collect();
    found.sort_by(|a, b| b.project.cmp(&a.project).then_with(|| a.name.cmp(&b.name)));
    found
}

/// How much of `hard` `used` is, in percent, rounded down; 0 when either
/// cannot be read, and 100 when nothing is allowed: it is full.
pub fn percent(used: &Quantity, hard: &Quantity) -> u32 {
    let (Some(used), Some(hard)) = (amount(&used.0), amount(&hard.0)) else {
        return 0;
    };
    if hard <= 0.0 {
        return 100;
    }
    // Rounded down, but not below what a float makes of an exact share.
    let share = (used / hard * 100.0 + 1e-9).floor();
    if share.is_finite() && share > 0.0 {
        share.min(f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

/// A quantity's amount, such as 1024 for `1Ki` and 0.25 for `250m`.
fn amount(quantity: &str) -> Option<f64> {
    let quantity = quantity.trim();
    let split = quantity
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '+' | '-')))
        .unwrap_or(quantity.len());
    let (number, suffix) = quantity.split_at(split);
    let number: f64 = number.parse().ok()?;
    let scale = match suffix {
        "" => 1.0,
        "n" => 1e-9,
        "u" => 1e-6,
        "m" => 1e-3,
        "k" => 1e3,
        "M" => 1e6,
        "G" => 1e9,
        "T" => 1e12,
        "P" => 1e15,
        "E" => 1e18,
        "Ki" => 1024.0,
        "Mi" => 1024f64.powi(2),
        "Gi" => 1024f64.powi(3),
        "Ti" => 1024f64.powi(4),
        "Pi" => 1024f64.powi(5),
        "Ei" => 1024f64.powi(6),
        exponent => {
            let power: i32 = exponent.strip_prefix(['e', 'E'])?.parse().ok()?;
            10f64.powi(power)
        }
    };
    Some(number * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn q(s: &str) -> Quantity {
        Quantity(s.to_owned())
    }

    #[test]
    fn a_share_reads_every_way_kubernetes_writes_a_quantity() {
        assert_eq!(percent(&q("352Mi"), &q("8Gi")), 4);
        assert_eq!(percent(&q("4Gi"), &q("8Gi")), 50);
        assert_eq!(percent(&q("210m"), &q("8")), 2);
        assert_eq!(percent(&q("2"), &q("2000m")), 100);
        assert_eq!(percent(&q("12"), &q("20")), 60);
        assert_eq!(percent(&q("1500M"), &q("1G")), 150);
        assert_eq!(percent(&q("1e3"), &q("2k")), 50);
        assert_eq!(percent(&q("1"), &q("0")), 100);
        assert_eq!(percent(&q("0"), &q("0")), 100);
        assert_eq!(percent(&q("a lot"), &q("8Gi")), 0);
    }

    fn quota(
        namespace: &str,
        name: &str,
        labels: Value,
        hard: Value,
        used: Value,
    ) -> Arc<ResourceQuota> {
        Arc::new(
            serde_json::from_value(json!({
                "metadata": {"name": name, "namespace": namespace, "labels": labels},
                "spec": {"hard": hard},
                "status": {"hard": hard, "used": used},
            }))
            .expect("a quota"),
        )
    }

    use serde_json::Value;

    fn ours() -> Value {
        json!({
            "app.kubernetes.io/managed-by": "appbahn",
            "appbahn.cloud/project": "shop",
            "appbahn.cloud/environment": "dev",
        })
    }

    #[test]
    fn a_namespace_shows_every_quota_fullest_first_and_the_projects_first() {
        let all = [
            quota(
                "shop-dev",
                "zz-platform",
                json!({}),
                json!({"pods": "10"}),
                json!({"pods": "9"}),
            ),
            quota(
                "shop-dev",
                "appbahn",
                ours(),
                json!({"requests.memory": "8Gi", "requests.cpu": "8", "pods": "30"}),
                json!({"requests.memory": "4Gi", "requests.cpu": "210m"}),
            ),
            quota(
                "shop-prod",
                "appbahn",
                ours(),
                json!({"pods": "1"}),
                json!({"pods": "1"}),
            ),
            // One of that name nobody keeps for the project is not the
            // project's.
            quota(
                "shop-dev",
                "appbahn",
                json!({}),
                json!({"pods": "1"}),
                json!({}),
            ),
        ];
        let found = quotas("shop-dev", &all);
        let names: Vec<(&str, bool)> = found.iter().map(|q| (q.name.as_str(), q.project)).collect();
        assert_eq!(
            names,
            [
                ("appbahn", true),
                ("appbahn", false),
                ("zz-platform", false)
            ]
        );
        assert_eq!(
            found[0].resources,
            [
                Usage {
                    resource: "requests.memory".into(),
                    used: "4Gi".into(),
                    hard: "8Gi".into(),
                    percent: 50,
                },
                Usage {
                    resource: "requests.cpu".into(),
                    used: "210m".into(),
                    hard: "8".into(),
                    percent: 2,
                },
                // Not counted yet.
                Usage {
                    resource: "pods".into(),
                    used: "0".into(),
                    hard: "30".into(),
                    percent: 0,
                },
            ]
        );
        assert_eq!(found[2].resources[0].percent, 90);
        assert_eq!(
            quota_question("shop-dev").permission(),
            "list resourcequotas in shop-dev"
        );
    }

    #[test]
    fn a_namespace_shows_each_limit_by_kind_and_resource() {
        let range: Arc<LimitRange> = Arc::new(
            serde_json::from_value(json!({
                "metadata": {"name": "appbahn", "namespace": "shop-dev", "labels": ours()},
                "spec": {"limits": [{
                    "type": "Container",
                    "defaultRequest": {"cpu": "50m", "memory": "64Mi"},
                    "default": {"memory": "512Mi"},
                    "max": {"memory": "8Gi"},
                }]},
            }))
            .expect("a LimitRange"),
        );
        let found = limits("shop-dev", &[range]);
        assert_eq!(
            found,
            [Limits {
                name: "appbahn".into(),
                project: true,
                items: vec![
                    Limit {
                        of: "Container".into(),
                        resource: "cpu".into(),
                        default_request: Some("50m".into()),
                        default_limit: None,
                        min: None,
                        max: None,
                    },
                    Limit {
                        of: "Container".into(),
                        resource: "memory".into(),
                        default_request: Some("64Mi".into()),
                        default_limit: Some("512Mi".into()),
                        min: None,
                        max: Some("8Gi".into()),
                    },
                ],
            }]
        );
        assert_eq!(limits("shop-prod", &found_none()), []);
    }

    fn found_none() -> Vec<Arc<LimitRange>> {
        Vec::new()
    }
}
