//! The kinds the UI reads besides its own: those templates observe, which
//! an operator creates between what an instance renders and the workloads
//! the UI shows, such as Strimzi's `StrimziPodSet` between a `Kafka` and its
//! pods, and those templates render, such as CloudNativePG's `Cluster`,
//! whose status the instance's tree shows. Each accepted template names the
//! first in `observes` and the second in its manifests; the controller keeps
//! one ClusterRole for each list that reads its kinds, and nothing else, and
//! that joins the UI's read-only role. A kind the cluster does not serve yet
//! is left out, and added once it is served.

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
use crate::watching::Failures;

/// How long after a CRD came the kinds not served are looked up again.
const LOOK_FOR: Duration = Duration::from_secs(60);

/// A kind the UI reads: its group and kind.
pub type Observed = (String, String);

/// The kinds of a role: from the templates, those it reads.
pub type Wanted = fn(&[Arc<ResourceTemplate>]) -> BTreeSet<Observed>;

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

/// The kinds the accepted templates among `templates` render that the UI
/// may read: of a named group but RBAC, and no Secret.
pub fn rendered(templates: &[Arc<ResourceTemplate>]) -> BTreeSet<Observed> {
    templates
        .iter()
        .filter(|t| accepted(t))
        .flat_map(|t| t.spec.rendered_kinds())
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

/// Keeps the role `name`, which reads the kinds `wanted` gives, in step
/// with the accepted templates and the kinds the cluster serves, until the
/// process ends.
pub async fn run(client: Client, installed: Installed, name: &'static str, wanted: Wanted) {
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
    let mut failures = Failures::new("watching templates");
    loop {
        let looking = Instant::now() < look_until;
        let retry = applied.is_none() || (looking && missing(&store, &plurals, wanted));
        tokio::select! {
            event = events.next() => match event {
                None => return,
                Some(Ok(event)) => {
                    failures.worked();
                    match event {
                        watcher::Event::InitDone => listed = true,
                        watcher::Event::Init | watcher::Event::InitApply(_) => continue,
                        _ => {}
                    }
                }
                Some(Err(error)) => {
                    failures.failed(&error);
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
        let kinds = wanted(&store.state());
        plurals.retain(|kind, _| kinds.contains(kind));
        // A kind no longer served keeps its plural: reading what is not
        // there grants nothing.
        for (group, kind) in &kinds {
            let key = (group.clone(), kind.clone());
            if !refresh && plurals.contains_key(&key) {
                continue;
            }
            match plural(&client, group, kind).await {
                Some(p) => {
                    plurals.insert(key, p);
                }
                None => tracing::debug!(role = name, %group, %kind, "a kind is not served yet"),
            }
        }
        refresh = false;
        let rules = by_group(&plurals);
        if applied.as_ref() == Some(&rules) {
            continue;
        }
        let role = rbac::ui_reads(name, &rules);
        let params = PatchParams::apply(FIELD_MANAGER).force();
        match roles.patch(name, &params, &Patch::Apply(&role)).await {
            Ok(_) => {
                let kinds: Vec<_> = plurals.keys().collect();
                tracing::info!(role = name, ?kinds, "the UI reads these kinds");
                applied = Some(rules);
            }
            Err(error) => {
                tracing::warn!(role = name, %error, "applying a role of the UI failed; retrying");
                applied = None;
            }
        }
    }
}

/// Whether an accepted template wants a kind with no plural yet.
fn missing(
    store: &Store<ResourceTemplate>,
    plurals: &BTreeMap<Observed, String>,
    wanted: Wanted,
) -> bool {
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
    use serde_json::{Value, json};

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
        let role = rbac::ui_reads(appbahn_api::OBSERVED_ROLE, &by_group(&plurals));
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
        let empty =
            serde_json::to_value(rbac::ui_reads(appbahn_api::OBSERVED_ROLE, &BTreeMap::new()))
                .expect("a role");
        assert_eq!(empty["rules"], json!([]));
    }

    /// A template that renders `kinds`, each `(apiVersion, kind)`.
    fn rendering(name: &str, kinds: &[(&str, &str)], accepted: bool) -> Arc<ResourceTemplate> {
        let manifests: Vec<Value> = kinds
            .iter()
            .enumerate()
            .map(|(at, (api_version, kind))| {
                json!({"id": format!("m{at}"), "template": {
                    "apiVersion": api_version, "kind": kind, "metadata": {"name": "${resource.metadata.name}"},
                }})
            })
            .collect();
        let status = if accepted { "True" } else { "False" };
        Arc::new(
            serde_json::from_value(json!({
                "apiVersion": "appbahn.cloud/v1alpha1",
                "kind": "ResourceTemplate",
                "metadata": {"name": name, "generation": 1},
                "spec": {
                    "crd": {"group": "templates.example.com", "kind": "Store", "plural": "stores", "version": "v1"},
                    "templateVersion": "1.0.0",
                    "manifests": manifests,
                },
                "status": {"conditions": [{
                    "type": "Accepted", "status": status, "reason": "r", "message": "",
                    "lastTransitionTime": "2026-12-14T10:00:00Z", "observedGeneration": 1,
                }]},
            }))
            .expect("a template"),
        )
    }

    #[test]
    fn the_rendered_role_reads_the_kinds_accepted_templates_render_but_core_rbac_and_secrets() {
        let templates = [
            rendering(
                "postgres",
                &[
                    ("postgresql.cnpg.io/v1", "Cluster"),
                    ("postgresql.cnpg.io/v1", "ScheduledBackup"),
                    ("postgresql.cnpg.io/v1", "Cluster"),
                ],
                true,
            ),
            rendering(
                "web",
                &[
                    // The core group, RBAC, Secrets of any group, and a
                    // kind left to an expression are never read.
                    ("v1", "ConfigMap"),
                    ("v1", "Secret"),
                    ("example.com/v1", "Secret"),
                    ("rbac.authorization.k8s.io/v1", "Role"),
                    ("${params.group}/v1", "Thing"),
                    ("apps/v1", "Deployment"),
                ],
                true,
            ),
            rendering("refused", &[("example.com/v1", "Refused")], false),
        ];
        let kinds: Vec<(String, String)> = rendered(&templates).into_iter().collect();
        let kinds: Vec<(&str, &str)> = kinds
            .iter()
            .map(|(g, k)| (g.as_str(), k.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("apps", "Deployment"),
                ("postgresql.cnpg.io", "Cluster"),
                ("postgresql.cnpg.io", "ScheduledBackup"),
            ]
        );
        let plurals: BTreeMap<Observed, String> = rendered(&templates)
            .into_iter()
            .map(|(g, k)| {
                let plural = format!("{}s", k.to_lowercase());
                ((g, k), plural)
            })
            .collect();
        let role = serde_json::to_value(rbac::ui_reads(
            appbahn_api::RENDERED_ROLE,
            &by_group(&plurals),
        ))
        .expect("a role");
        assert_eq!(role["metadata"]["name"], "appbahn-ui-rendered");
        assert_eq!(
            role["metadata"]["labels"][appbahn_api::AGGREGATE_TO_UI],
            "true"
        );
        assert_eq!(
            role["rules"],
            json!([
                {"apiGroups": ["apps"], "resources": ["deployments"], "verbs": ["get", "list", "watch"]},
                {"apiGroups": ["postgresql.cnpg.io"], "resources": ["clusters", "scheduledbackups"], "verbs": ["get", "list", "watch"]},
            ])
        );
    }
}
