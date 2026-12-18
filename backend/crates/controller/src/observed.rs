//! The kinds templates observe: an operator creates objects of its own
//! kinds between what an instance renders and the workloads the UI shows,
//! such as Strimzi's `StrimziPodSet` between a `Kafka` and its pods. Each
//! accepted template names them in `observes`; the controller keeps one
//! ClusterRole that reads all of them, and nothing else, and that joins the
//! UI's read-only role. A kind the cluster does not serve yet is left out,
//! and added once it is served.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use appbahn_api::{FIELD_MANAGER, ResourceTemplate};
use futures::StreamExt;
use k8s_openapi::api::rbac::v1::ClusterRole;
use kube::api::{Patch, PatchParams};
use kube::runtime::reflector::{self, Store};
use kube::runtime::{WatchStreamExt, watcher};
use kube::{Api, Client};
use tokio::time::Instant;

use crate::instances::accepted;
use crate::rbac;
use crate::requirements::Installed;

/// How long after a CRD came the kinds not served are looked up again.
const LOOK_FOR: Duration = Duration::from_secs(60);

/// A kind a template observes: its group and kind.
pub type Observed = (String, String);

/// The kinds the accepted templates among `templates` observe: those of
/// templates whose current spec was accepted, and only the entries the
/// template check lets through.
pub fn wanted(templates: &[Arc<ResourceTemplate>]) -> BTreeSet<Observed> {
    templates
        .iter()
        .filter(|t| accepted(t))
        .flat_map(|t| t.spec.observes.iter())
        .filter_map(|entry| appbahn_template::check::observed(entry).ok())
        .map(|(group, kind)| (group.to_owned(), kind.to_owned()))
        .collect()
}

/// The plural of `kind` in `group`, as the cluster serves it; none while
/// it does not.
async fn plural(client: &Client, group: &str, kind: &str) -> Option<String> {
    let found = kube::discovery::group(client, group).await.ok()?;
    found
        .recommended_kind(kind)
        .map(|(resource, _)| resource.plural)
}

/// Keeps the observed role in step with the accepted templates and the
/// kinds the cluster serves, until the process ends.
pub async fn run(client: Client, installed: Installed) {
    let (store, writer) = reflector::store();
    let events = reflector::reflector(
        writer,
        watcher(
            Api::<ResourceTemplate>::all(client.clone()),
            watcher::Config::default(),
        )
        .default_backoff(),
    );
    let mut events = std::pin::pin!(events);
    let mut served = installed.changes();
    let roles = Api::<ClusterRole>::all(client.clone());
    let mut listed = false;
    let mut plurals: BTreeMap<Observed, String> = BTreeMap::new();
    let mut applied: Option<BTreeMap<String, BTreeSet<String>>> = None;
    // Until when a kind not served is looked up again: for a while after a
    // CRD came, as discovery may lag behind it, and not forever, as a
    // template may observe a kind of an operator that is not installed.
    let mut look_until = Instant::now();
    // Whether a CRD came or went since the plurals were looked up.
    let mut refresh = false;
    loop {
        let looking = Instant::now() < look_until;
        let retry = applied.is_none() || (looking && missing(&store, &plurals));
        tokio::select! {
            event = events.next() => match event {
                None => return,
                Some(Ok(watcher::Event::InitDone)) => listed = true,
                Some(Ok(watcher::Event::Init | watcher::Event::InitApply(_))) => continue,
                Some(Ok(_)) => {}
                Some(Err(error)) => {
                    tracing::warn!(%error, "watching templates failed");
                    continue;
                }
            },
            changed = served.changed() => {
                if changed.is_err() {
                    return;
                }
                // A CRD came or went: its kind may be served under another
                // plural now.
                refresh = true;
                look_until = Instant::now() + LOOK_FOR;
            }
            () = tokio::time::sleep(crate::retry()), if listed && retry => {}
        }
        if !listed {
            continue;
        }
        let wanted = wanted(&store.state());
        plurals.retain(|kind, _| wanted.contains(kind));
        // A kind no longer served keeps its plural: reading what is not
        // there grants nothing.
        for (group, kind) in &wanted {
            let key = (group.clone(), kind.clone());
            if !refresh && plurals.contains_key(&key) {
                continue;
            }
            match plural(&client, group, kind).await {
                Some(p) => {
                    plurals.insert(key, p);
                }
                None => tracing::debug!(%group, %kind, "an observed kind is not served yet"),
            }
        }
        refresh = false;
        let rules = by_group(&plurals);
        if applied.as_ref() == Some(&rules) {
            continue;
        }
        let role = rbac::observed(&rules);
        let params = PatchParams::apply(FIELD_MANAGER).force();
        match roles
            .patch(appbahn_api::OBSERVED_ROLE, &params, &Patch::Apply(&role))
            .await
        {
            Ok(_) => {
                let kinds: Vec<_> = plurals.keys().collect();
                tracing::info!(?kinds, "the UI reads the observed kinds");
                applied = Some(rules);
            }
            Err(error) => {
                tracing::warn!(%error, "applying the observed role failed; retrying");
                applied = None;
            }
        }
    }
}

/// Whether an accepted template observes a kind with no plural yet.
fn missing(store: &Store<ResourceTemplate>, plurals: &BTreeMap<Observed, String>) -> bool {
    wanted(&store.state())
        .iter()
        .any(|kind| !plurals.contains_key(kind))
}

/// The plurals of `plurals`, by group.
pub fn by_group(plurals: &BTreeMap<Observed, String>) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for ((group, _), plural) in plurals {
        out.entry(group.clone()).or_default().insert(plural.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn template(
        name: &str,
        observes: &[&str],
        accepted: Option<(&str, i64)>,
    ) -> Arc<ResourceTemplate> {
        let conditions = accepted
            .map(|(status, generation)| {
                json!([{
                    "type": "Accepted", "status": status, "reason": "r", "message": "",
                    "lastTransitionTime": "2026-12-14T10:00:00Z", "observedGeneration": generation,
                }])
            })
            .unwrap_or(json!([]));
        Arc::new(
            serde_json::from_value(json!({
                "apiVersion": "appbahn.cloud/v1alpha1",
                "kind": "ResourceTemplate",
                "metadata": {"name": name, "generation": 2},
                "spec": {
                    "crd": {"group": "templates.example.com", "kind": "Store", "plural": "stores", "version": "v1"},
                    "templateVersion": "1.0.0",
                    "observes": observes,
                },
                "status": {"conditions": conditions},
            }))
            .expect("a template"),
        )
    }

    #[test]
    fn the_role_reads_what_the_accepted_templates_observe_and_nothing_else() {
        let templates = [
            template(
                "kafka",
                &["core.strimzi.io/StrimziPodSet", "example.com/Thing"],
                Some(("True", 2)),
            ),
            template(
                "other",
                &["example.com/Thing", "example.com/Other"],
                Some(("True", 2)),
            ),
            // Not accepted, accepted for an older spec, not checked yet.
            template("refused", &["example.com/Refused"], Some(("False", 2))),
            template("stale", &["example.com/Stale"], Some(("True", 1))),
            template("new", &["example.com/New"], None),
            // An entry the check refuses never reaches the role.
            template(
                "secrets",
                &["Secret", "rbac.authorization.k8s.io/Role"],
                Some(("True", 2)),
            ),
        ];
        let wanted = wanted(&templates);
        let kinds: Vec<(&str, &str)> = wanted
            .iter()
            .map(|(g, k)| (g.as_str(), k.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("core.strimzi.io", "StrimziPodSet"),
                ("example.com", "Other"),
                ("example.com", "Thing"),
            ]
        );
        // The kind the cluster does not serve yet is left out.
        let plurals: BTreeMap<Observed, String> = wanted
            .into_iter()
            .filter(|(_, k)| k != "Other")
            .map(|(g, k)| {
                let plural = format!("{}s", k.to_lowercase());
                ((g, k), plural)
            })
            .collect();
        let role = rbac::observed(&by_group(&plurals));
        let role = serde_json::to_value(role).expect("a role");
        assert_eq!(role["metadata"]["name"], appbahn_api::OBSERVED_ROLE);
        assert_eq!(
            role["metadata"]["labels"][appbahn_api::AGGREGATE_TO_UI],
            "true"
        );
        assert_eq!(
            role["rules"],
            json!([
                {"apiGroups": ["core.strimzi.io"], "resources": ["strimzipodsets"], "verbs": ["get", "list", "watch"]},
                {"apiGroups": ["example.com"], "resources": ["things"], "verbs": ["get", "list", "watch"]},
            ])
        );
        // With nothing observed, the role reads nothing.
        let empty = serde_json::to_value(rbac::observed(&BTreeMap::new())).expect("a role");
        assert_eq!(empty["rules"], json!([]));
    }
}
