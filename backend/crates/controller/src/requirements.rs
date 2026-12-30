//! Feature detection: the controller follows the cluster's CRDs and knows
//! which kinds they serve, so a template and its instances can tell which
//! of the CRDs the template requires are missing. Nothing is installed: the
//! template's install hint says how.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use appbahn_api::{MISSING_REQUIREMENT, REQUIREMENTS_MET, RequiredCrd};
use futures::{Stream, StreamExt};
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::runtime::wait::{Condition, conditions};
use kube::runtime::{WatchStreamExt, watcher};
use kube::{Api, Client, ResourceExt};
use tokio::sync::{mpsc, watch};

use crate::watching::Failures;

/// A kind a CRD serves: its group, version and kind.
pub type Served = (String, String, String);

/// What a CRD serves: each version of its kind, and its plural.
type Serving = (Vec<Served>, String);

/// The kinds the cluster's CRDs serve, followed live; cheap to clone.
#[derive(Clone)]
pub struct Installed {
    served: Arc<RwLock<BTreeSet<Served>>>,
    /// The plural of each kind a CRD serves, by its group and kind.
    plurals: Arc<RwLock<BTreeMap<(String, String), String>>>,
    /// Counts the changes of the served kinds.
    changes: Arc<watch::Sender<u64>>,
}

impl Default for Installed {
    fn default() -> Self {
        Installed {
            served: Arc::default(),
            plurals: Arc::default(),
            changes: Arc::new(watch::channel(0).0),
        }
    }
}

impl Installed {
    /// Follows the CRDs until the process ends. Returns once they are listed,
    /// or after 60 seconds, with a stream that yields, each time the set of
    /// served kinds changes, the kinds that came or went.
    pub async fn follow(
        client: &Client,
    ) -> (
        Installed,
        impl Stream<Item = BTreeSet<Served>> + Send + 'static,
    ) {
        let installed = Installed::default();
        let changes = installed.changes.clone();
        let mut listed = installed.changes();
        let (changed_tx, changed_rx) = mpsc::unbounded_channel();
        let events = watcher(
            Api::<CustomResourceDefinition>::all(client.clone()),
            watcher::Config::default(),
        )
        .default_backoff();
        let this = installed.clone();
        tokio::spawn(async move {
            let mut events = std::pin::pin!(events);
            let mut by_crd: HashMap<String, Serving> = HashMap::new();
            let mut failures = Failures::new("watching CRDs");
            let mut listing: HashMap<String, Serving> = HashMap::new();
            while let Some(event) = events.next().await {
                if event.is_ok() {
                    failures.worked();
                }
                match event {
                    // A (re)list: the set changes once it is all in.
                    Ok(watcher::Event::Init) => {
                        listing.clear();
                        continue;
                    }
                    Ok(watcher::Event::InitApply(crd)) => {
                        listing.insert(crd.name_any(), serves(&crd));
                        continue;
                    }
                    Ok(watcher::Event::InitDone) => by_crd = std::mem::take(&mut listing),
                    Ok(watcher::Event::Apply(crd)) => {
                        by_crd.insert(crd.name_any(), serves(&crd));
                    }
                    Ok(watcher::Event::Delete(crd)) => {
                        by_crd.remove(&crd.name_any());
                    }
                    Err(error) => {
                        failures.failed(&error);
                        continue;
                    }
                }
                let changed = this.set(&by_crd);
                if !changed.is_empty() || *changes.borrow() == 0 {
                    changes.send_modify(|n| *n += 1);
                }
                if !changed.is_empty() {
                    // Nobody may be listening yet, or any more.
                    let _ = changed_tx.send(changed);
                }
            }
        });
        if tokio::time::timeout(Duration::from_secs(60), listed.wait_for(|n| *n > 0))
            .await
            .is_err()
        {
            tracing::warn!("the CRDs are not listed after 60 seconds");
        }
        let stream = futures::stream::unfold(changed_rx, |mut rx| async move {
            rx.recv().await.map(|changed| (changed, rx))
        });
        (installed, stream)
    }

    /// Sets what the CRDs, by name, serve now; returns the kinds that came
    /// or went.
    fn set(&self, by_crd: &HashMap<String, Serving>) -> BTreeSet<Served> {
        let served: BTreeSet<Served> = by_crd.values().flat_map(|(s, _)| s).cloned().collect();
        *self.plurals.write().expect("the plurals lock") = by_crd
            .values()
            .filter_map(|(s, plural)| {
                let (group, _, kind) = s.first()?;
                Some(((group.clone(), kind.clone()), plural.clone()))
            })
            .collect();
        let mut current = self.served.write().expect("the CRDs lock");
        let changed = current.symmetric_difference(&served).cloned().collect();
        *current = served;
        changed
    }

    /// The installed set of these kinds, for tests.
    #[cfg(test)]
    fn of(served: &[(&str, &str, &str)]) -> Installed {
        let installed = Installed::default();
        *installed.served.write().expect("the CRDs lock") = served
            .iter()
            .map(|(g, v, k)| ((*g).to_owned(), (*v).to_owned(), (*k).to_owned()))
            .collect();
        installed
    }

    /// The plural of `kind` in `group`, while a CRD serves it.
    pub fn plural(&self, group: &str, kind: &str) -> Option<String> {
        self.plurals
            .read()
            .expect("the plurals lock")
            .get(&(group.to_owned(), kind.to_owned()))
            .cloned()
    }

    /// Whether a CRD serves a kind of `group`.
    pub fn serves_group(&self, group: &str) -> bool {
        self.served
            .read()
            .expect("the CRDs lock")
            .iter()
            .any(|(g, _, _)| g == group)
    }

    /// A receiver that sees each change of the served kinds from now on.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Whether one of the kinds of `required` is among `kinds`.
    pub fn concerns(required: &[RequiredCrd], kinds: &BTreeSet<Served>) -> bool {
        required.iter().any(|r| {
            r.group_version().is_some_and(|(group, version)| {
                kinds.contains(&(group.to_owned(), version.to_owned(), r.kind.clone()))
            })
        })
    }

    /// The kinds of `required` no CRD serves, in their order.
    pub fn missing<'a>(&self, required: &'a [RequiredCrd]) -> Vec<&'a RequiredCrd> {
        unserved(&self.served.read().expect("the CRDs lock"), required)
    }

    /// The kinds of `required` that the API server's CRDs do not serve
    /// right now, read from it: what `missing` says once the watch of the
    /// CRDs has caught up.
    pub async fn missing_now<'a>(
        &self,
        client: &Client,
        required: &'a [RequiredCrd],
    ) -> Result<Vec<&'a RequiredCrd>, kube::Error> {
        let crds = Api::<CustomResourceDefinition>::all(client.clone());
        let mut missing = Vec::new();
        for kind in required {
            let name = kind.group_version().and_then(|(group, version)| {
                let plural = self.plural(group, &kind.kind)?;
                Some((format!("{plural}.{group}"), version))
            });
            let served = match name {
                Some((name, version)) => crds
                    .get_opt(&name)
                    .await?
                    .is_some_and(|crd| serves(&crd).0.iter().any(|(_, v, _)| v == version)),
                None => false,
            };
            if !served {
                missing.push(kind);
            }
        }
        Ok(missing)
    }
}

/// The kinds of `required` that are not among `served`, in their order.
pub fn unserved<'a>(
    served: &BTreeSet<Served>,
    required: &'a [RequiredCrd],
) -> Vec<&'a RequiredCrd> {
    required
        .iter()
        .filter(|r| {
            let Some((group, version)) = r.group_version() else {
                return true;
            };
            !served.contains(&(group.to_owned(), version.to_owned(), r.kind.clone()))
        })
        .collect()
}

/// The kinds a CRD serves: each served version of its kind, once it is
/// established and while it is not being deleted; and its plural.
fn serves(crd: &CustomResourceDefinition) -> Serving {
    let plural = crd.spec.names.plural.clone();
    if !conditions::is_crd_established().matches_object(Some(crd))
        || crd.metadata.deletion_timestamp.is_some()
    {
        return (Vec::new(), plural);
    }
    let served = crd
        .spec
        .versions
        .iter()
        .filter(|v| v.served)
        .map(|v| {
            (
                crd.spec.group.clone(),
                v.name.clone(),
                crd.spec.names.kind.clone(),
            )
        })
        .collect();
    (served, plural)
}

/// The `RequirementsMet` condition for these missing kinds of the
/// `required` ones: its status, reason and message.
pub fn condition(
    required: &[RequiredCrd],
    missing: &[&RequiredCrd],
) -> (&'static str, &'static str, String) {
    match missing {
        [] if required.is_empty() => ("True", REQUIREMENTS_MET, "no CRD is required".to_owned()),
        [] => (
            "True",
            REQUIREMENTS_MET,
            "every required CRD is installed".to_owned(),
        ),
        [one] => (
            "False",
            MISSING_REQUIREMENT,
            format!("the CRD of {one} is not installed; install its operator"),
        ),
        many => (
            "False",
            MISSING_REQUIREMENT,
            format!(
                "the CRDs of {} are not installed; install their operators",
                many.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn required(api_version: &str, kind: &str) -> RequiredCrd {
        RequiredCrd {
            api_version: api_version.into(),
            kind: kind.into(),
        }
    }

    #[test]
    fn a_missing_required_crd_is_named_in_the_condition() {
        let installed = Installed::of(&[("postgresql.cnpg.io", "v1", "Cluster")]);
        let wanted = [
            required("postgresql.cnpg.io/v1", "Cluster"),
            required("kafka.strimzi.io/v1beta2", "KafkaTopic"),
        ];
        let missing = installed.missing(&wanted);
        assert_eq!(missing, [&wanted[1]]);
        assert_eq!(
            condition(&wanted, &missing),
            (
                "False",
                "MissingRequirement",
                "the CRD of KafkaTopic (kafka.strimzi.io/v1beta2) is not installed; install its operator"
                    .to_owned()
            )
        );
        assert_eq!(condition(&wanted, &[]).0, "True");
        assert_eq!(condition(&[], &[]).2, "no CRD is required");
        let two = condition(&wanted, &[&wanted[0], &wanted[1]]).2;
        assert!(two.starts_with("the CRDs of Cluster (postgresql.cnpg.io/v1), KafkaTopic"));
    }

    #[test]
    fn a_change_of_served_kinds_concerns_only_the_templates_that_require_one() {
        let changed: BTreeSet<Served> = [(
            "postgresql.cnpg.io".to_owned(),
            "v1".to_owned(),
            "Cluster".to_owned(),
        )]
        .into();
        let cluster = required("postgresql.cnpg.io/v1", "Cluster");
        let topic = required("kafka.strimzi.io/v1beta2", "KafkaTopic");
        assert!(Installed::concerns(&[topic.clone(), cluster], &changed));
        assert!(!Installed::concerns(&[topic], &changed));
        assert!(!Installed::concerns(&[], &changed));
        assert!(!Installed::concerns(
            &[required("postgresql.cnpg.io/v1beta1", "Cluster")],
            &changed
        ));
    }

    /// CloudNativePG's CRD of `Cluster`, established, serving `v1`.
    fn cluster_crd() -> serde_json::Value {
        json!({
            "metadata": {"name": "clusters.postgresql.cnpg.io"},
            "spec": {
                "group": "postgresql.cnpg.io",
                "scope": "Namespaced",
                "names": {"kind": "Cluster", "plural": "clusters"},
                "versions": [
                    {"name": "v1", "served": true, "storage": true},
                    {"name": "v1beta1", "served": false, "storage": false},
                ],
            },
            "status": {"conditions": [{"type": "Established", "status": "True"}]},
        })
    }

    #[tokio::test]
    async fn a_crd_the_api_server_deletes_is_missing_before_the_watch_says_so() {
        let (client, seen) = crate::apply::tests::server(|_, nth| match nth {
            0 => (200, cluster_crd()),
            1 => {
                let mut leaving = cluster_crd();
                leaving["metadata"]["deletionTimestamp"] = json!("2026-01-01T00:00:00Z");
                (200, leaving)
            }
            _ => crate::apply::tests::status(404, "NotFound"),
        });
        let crd: CustomResourceDefinition = serde_json::from_value(cluster_crd()).expect("a CRD");
        let installed = Installed::default();
        installed.set(&HashMap::from([(crd.name_any(), serves(&crd))]));
        let cluster = [required("postgresql.cnpg.io/v1", "Cluster")];
        let now = async || {
            let missing = installed.missing_now(&client, &cluster).await;
            missing.expect("read the CRD").len()
        };

        assert_eq!(now().await, 0, "the API server serves it");
        assert_eq!(now().await, 1, "the API server deletes it");
        assert_eq!(now().await, 1, "the API server has it no more");
        assert!(installed.missing(&cluster).is_empty(), "the watch lags");
        assert_eq!(
            seen.lock().expect("the log")[0].1,
            "/apis/apiextensions.k8s.io/v1/customresourcedefinitions/clusters.postgresql.cnpg.io"
        );
        // A kind no CRD served, by the watch, needs no request.
        let topic = [required("kafka.strimzi.io/v1beta2", "KafkaTopic")];
        assert_eq!(
            installed
                .missing_now(&client, &topic)
                .await
                .expect("no read")
                .len(),
            1
        );
        assert_eq!(seen.lock().expect("the log").len(), 3);
    }

    #[test]
    fn a_crd_serves_its_served_versions_once_established_and_until_deleted() {
        let mut crd: CustomResourceDefinition =
            serde_json::from_value(cluster_crd()).expect("a CRD");
        let served = [(
            "postgresql.cnpg.io".to_owned(),
            "v1".to_owned(),
            "Cluster".to_owned(),
        )];
        assert_eq!(serves(&crd), (served.to_vec(), "clusters".to_owned()));
        let installed = Installed::default();
        let by_crd = HashMap::from([("clusters.postgresql.cnpg.io".to_owned(), serves(&crd))]);
        assert_eq!(installed.set(&by_crd), served.clone().into());
        assert_eq!(
            installed.plural("postgresql.cnpg.io", "Cluster").as_deref(),
            Some("clusters")
        );
        assert!(installed.serves_group("postgresql.cnpg.io"));
        assert_eq!(installed.plural("postgresql.cnpg.io", "Backup"), None);
        assert!(!installed.serves_group("kafka.strimzi.io"));
        crd.metadata.deletion_timestamp =
            Some(k8s_openapi::apimachinery::pkg::apis::meta::v1::Time(
                k8s_openapi::jiff::Timestamp::now(),
            ));
        assert!(serves(&crd).0.is_empty());
        let by_crd = HashMap::from([("clusters.postgresql.cnpg.io".to_owned(), serves(&crd))]);
        assert_eq!(installed.set(&by_crd), served.into());
        assert_eq!(installed.plural("postgresql.cnpg.io", "Cluster"), None);
        assert!(!installed.serves_group("postgresql.cnpg.io"));
        crd.metadata.deletion_timestamp = None;
        crd.status = None;
        assert!(serves(&crd).0.is_empty());
    }
}
