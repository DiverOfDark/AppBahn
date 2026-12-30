//! Why an instance is not ready, in a developer's words: a few words for
//! its node on the canvas, such as `waits for orders-db to be Ready` or
//! `image cannot be pulled`, and a sentence or two for its tooltip and its
//! view's head. Never its template's readiness expression, which only the
//! Kubernetes tab shows.
//!
//! The reason comes from what the UI already reads, and from nothing a
//! template would have to say for it: the instance's conditions, which the
//! controller writes, with the template's own; what fills its slots; and
//! the workloads it runs, read live. The first of these that holds wins:
//!
//! 1. the controller has not reported on its latest change yet;
//! 2. the controller reports a failure: an object refused, a render that
//!    failed, a name taken, a slot filled by what cannot fill it;
//! 3. a condition of the template's own says something failed, such as
//!    `BuildFailed`, with its message;
//! 4. a CRD its template requires is not installed;
//! 5. a resource that fills one of its slots is not Ready, or a slot is
//!    not filled;
//! 6. a condition of the template's own says work is under way, such as
//!    `Building`;
//! 7. its workloads: a container that cannot run, by Kubernetes' reason
//!    for it, a workload missing or degraded, then how many pods are
//!    ready;
//! 8. else, its template's readiness check does not hold yet.

use appbahn_api::{DATA_PROTECTED, DEPENDENCIES_READY, READY, RENDERED, REQUIREMENTS_MET};
use kube::ResourceExt;
use kube::api::DynamicObject;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::status::{Condition, Dependency, State};
use crate::workloads::{CANNOT_CREATE_PODS, Health, STUCK, Workload};

/// Why an instance is not ready.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Why {
    /// A few words, lowercase, such as `waits for orders-db to be Ready`.
    pub short: String,
    /// All of it, in a sentence or two.
    pub detail: String,
    /// Whether something failed, rather than that it waits.
    pub failed: bool,
    /// Where it comes from.
    pub source: Source,
}

/// Where a reason comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = WhySource)]
pub enum Source {
    /// The conditions the controller writes on every instance.
    Controller,
    /// A condition of the template's own.
    Template,
    /// What fills its slots.
    Dependency,
    /// The workloads it runs.
    Workload,
    /// Its template's readiness check.
    Readiness,
}

/// What the reason is found from.
pub struct Facts<'a> {
    pub state: State,
    pub conditions: &'a [Condition],
    pub dependencies: &'a [Dependency],
    /// Its workloads, as far as the person may see them.
    pub workloads: &'a [Workload],
    /// Every pod they run, as far as the person may list pods.
    pub pods: &'a [&'a DynamicObject],
}

/// The conditions the controller writes on every instance; any other is
/// the template's own.
const OWN: &[&str] = &[
    REQUIREMENTS_MET,
    DEPENDENCIES_READY,
    RENDERED,
    READY,
    DATA_PROTECTED,
];

/// The reasons of a condition of the controller's that is not `True`
/// because it waits for something, not because something failed.
const WAITING: &[&str] = &[
    "WaitingForValue",
    "WaitingForDependencies",
    "DependencyNotReady",
    "RequirementsNotMet",
    "MissingRequirement",
    "NotReady",
    "NotRendered",
];

/// The reasons that say a CRD the template requires is missing.
const MISSING_CRD: &[&str] = &["MissingRequirement", "RequirementsNotMet"];

/// The reasons that say the instance waits for what fills its slots.
const DEPENDENCIES: &[&str] = &["WaitingForDependencies", "DependencyNotReady"];

/// Why the instance is not ready; none when it is.
pub fn why(facts: &Facts<'_>) -> Option<Why> {
    if facts.state == State::Ready {
        return None;
    }
    if facts.state == State::Pending {
        return Some(Why {
            short: "waits for the controller".to_owned(),
            detail: "The controller has not reported on its latest change yet.".to_owned(),
            failed: false,
            source: Source::Controller,
        });
    }
    controller_failure(facts.conditions)
        .or_else(|| template_condition(facts.conditions, true))
        .or_else(|| missing_crd(facts.conditions))
        .or_else(|| dependency(facts))
        .or_else(|| template_condition(facts.conditions, false))
        .or_else(|| stuck(facts.pods))
        .or_else(|| workload(facts.workloads))
        .or_else(|| Some(readiness(facts.conditions)))
}

/// A condition's kind in words: `BuildFailed` as `build failed`.
fn words(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.char_indices() {
        if c.is_uppercase() && i > 0 {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// A message as a sentence: its first letter upper case, ending with a
/// full stop. A message that holds a template's expression says so
/// instead, since only the Kubernetes tab shows expressions.
fn sentence(message: &str, instead: &str) -> String {
    let message = message.trim();
    let text = if message.is_empty() || message.contains("${") {
        instead
    } else {
        message
    };
    let mut out: String = text.chars().take(1).flat_map(char::to_uppercase).collect();
    out.push_str(&text[text.chars().next().map_or(0, char::len_utf8)..]);
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// The condition `type_`, when it is `False`.
fn failing<'a>(conditions: &'a [Condition], type_: &str) -> Option<&'a Condition> {
    conditions
        .iter()
        .find(|c| c.type_ == type_ && c.status == "False")
}

/// A failure the controller reports, upstream first: what it requires,
/// then its slots, its render, and its readiness.
fn controller_failure(conditions: &[Condition]) -> Option<Why> {
    let c = [REQUIREMENTS_MET, DEPENDENCIES_READY, RENDERED, READY]
        .iter()
        .filter_map(|t| failing(conditions, t))
        .find(|c| !WAITING.contains(&c.reason.as_str()))?;
    let short = match c.reason.as_str() {
        "RenderFailed" => "its template cannot render it".to_owned(),
        "ApplyFailed" => "Kubernetes refused an object".to_owned(),
        "Conflict" => "its name is taken".to_owned(),
        "MissingSecretParameter" => "a secret parameter has no value".to_owned(),
        "OutputFailed" => "its outputs cannot be written".to_owned(),
        "OutputNotAllowed" => "an output reads what it may not".to_owned(),
        "InvalidDependency" => "a slot holds what cannot fill it".to_owned(),
        "DependencyCycle" => "its dependencies form a cycle".to_owned(),
        "NotGranted" => "uses a resource not granted to it".to_owned(),
        "VolumeInUse" => "its volume is in use elsewhere".to_owned(),
        "ConditionFailed" => "a condition of its template failed".to_owned(),
        "" => format!("{} failed", words(&c.type_)),
        other => words(other),
    };
    let detail = sentence(
        &c.message,
        &format!("{short}; the Kubernetes tab says more"),
    );
    Some(Why {
        short,
        detail,
        failed: true,
        source: Source::Controller,
    })
}

/// A condition of the template's own that holds: one that says something
/// failed, when `failed`, else one that says work is under way.
fn template_condition(conditions: &[Condition], failed: bool) -> Option<Why> {
    let c = conditions.iter().find(|c| {
        !OWN.contains(&c.type_.as_str())
            && c.status == "True"
            && if failed {
                ["Failed", "Failure", "Error"]
                    .iter()
                    .any(|end| c.type_.ends_with(end))
            } else {
                c.type_.ends_with("ing")
            }
    })?;
    let short = words(&c.type_);
    Some(Why {
        detail: sentence(&c.message, &short),
        short,
        failed,
        source: Source::Template,
    })
}

/// A CRD its template requires that is not installed.
fn missing_crd(conditions: &[Condition]) -> Option<Why> {
    let c = failing(conditions, REQUIREMENTS_MET)
        .filter(|c| MISSING_CRD.contains(&c.reason.as_str()))?;
    Some(Why {
        short: "needs an operator that is not installed".to_owned(),
        detail: sentence(&c.message, "A CRD its template requires is not installed"),
        failed: false,
        source: Source::Controller,
    })
}

/// A resource that fills one of its slots and is not Ready, or a slot the
/// controller says it waits for.
fn dependency(facts: &Facts<'_>) -> Option<Why> {
    if let Some(d) = facts.dependencies.iter().find(|d| !d.ready) {
        let slot = match &d.entry {
            Some(entry) => format!("{} ({entry})", d.slot),
            None => d.slot.clone(),
        };
        return Some(Why {
            short: format!("waits for {} to be Ready", d.name),
            detail: format!("{}, which fills its slot {slot}, is not Ready yet.", d.name),
            failed: false,
            source: Source::Dependency,
        });
    }
    let c = [REQUIREMENTS_MET, DEPENDENCIES_READY]
        .iter()
        .filter_map(|t| failing(facts.conditions, t))
        .find(|c| DEPENDENCIES.contains(&c.reason.as_str()))?;
    Some(Why {
        short: "waits for its dependencies".to_owned(),
        detail: sentence(
            &c.message,
            "A slot is not filled, or what fills it is not Ready",
        ),
        failed: false,
        source: Source::Dependency,
    })
}

/// Kubernetes' reason for a container that cannot run, in words.
fn stuck_words(reason: &str) -> &'static str {
    match reason {
        "ImagePullBackOff" | "ErrImagePull" => "image cannot be pulled",
        "InvalidImageName" => "image name is invalid",
        "CrashLoopBackOff" => "keeps crashing",
        "CreateContainerConfigError" => "container config is invalid",
        "CreateContainerError" | "RunContainerError" => "container cannot start",
        "Evicted" => "a pod was evicted",
        _ => "a pod failed",
    }
}

/// The first container of these pods that cannot run, or the first pod
/// that failed.
fn stuck(pods: &[&DynamicObject]) -> Option<Why> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    for pod in pods {
        let status = &pod.data["status"];
        for key in ["initContainerStatuses", "containerStatuses"] {
            for c in status[key].as_array().into_iter().flatten() {
                let waiting = &c["state"]["waiting"];
                let reason = text(&waiting["reason"]);
                if STUCK.contains(&reason.as_str()) {
                    let message = text(&waiting["message"]);
                    let said = if message.is_empty() {
                        &reason
                    } else {
                        &message
                    };
                    return Some(Why {
                        short: stuck_words(&reason).to_owned(),
                        detail: sentence(
                            &format!(
                                "Pod {}, container {}: {said}",
                                pod.name_any(),
                                text(&c["name"])
                            ),
                            &reason,
                        ),
                        failed: true,
                        source: Source::Workload,
                    });
                }
            }
        }
        if status["phase"] == "Failed" {
            let reason = text(&status["reason"]);
            let message = text(&status["message"]);
            return Some(Why {
                short: stuck_words(&reason).to_owned(),
                detail: sentence(
                    &format!(
                        "Pod {} failed{}",
                        pod.name_any(),
                        if message.is_empty() {
                            String::new()
                        } else {
                            format!(": {message}")
                        }
                    ),
                    "A pod failed",
                ),
                failed: true,
                source: Source::Workload,
            });
        }
    }
    None
}

/// The value of a workload's fact `label`.
fn fact<'a>(w: &'a Workload, labels: &[&str]) -> Option<&'a str> {
    w.facts
        .iter()
        .find(|f| labels.contains(&f.label.as_str()))
        .map(|f| f.value.as_str())
}

/// `N of M ready`, as a workload's facts count its pods, when fewer than
/// all are.
fn short_of_pods(w: &Workload) -> Option<String> {
    let value = fact(w, &["Replicas", "Pods"])?;
    let (ready, desired) = value.strip_suffix(" ready")?.split_once(" of ")?;
    (ready != desired).then(|| format!("{ready} of {desired} pods ready"))
}

/// A workload missing, degraded, or still on its way, worst first.
fn workload(workloads: &[Workload]) -> Option<Why> {
    let named = |w: &Workload| format!("{} {}", w.kind, w.name);
    if let Some((w, message)) = workloads
        .iter()
        .find_map(|w| fact(w, &[CANNOT_CREATE_PODS]).map(|m| (w, m)))
    {
        let short = if message.contains("exceeded quota") {
            "over the namespace's quota"
        } else {
            "cannot create its pods"
        };
        return Some(Why {
            short: short.to_owned(),
            detail: sentence(
                &format!("{} cannot create its pods: {message}", named(w)),
                &format!("{} cannot create its pods", named(w)),
            ),
            failed: true,
            source: Source::Workload,
        });
    }
    if let Some(w) = workloads.iter().find(|w| w.health == Some(Health::Missing)) {
        return Some(Why {
            short: format!("{} is missing", named(w)),
            detail: format!(
                "It rendered {}, and the cluster does not hold it.",
                named(w)
            ),
            failed: true,
            source: Source::Workload,
        });
    }
    if let Some(w) = workloads
        .iter()
        .find(|w| w.health == Some(Health::Degraded))
    {
        let short = short_of_pods(w)
            .or_else(|| {
                (fact(w, &["Last run"]).is_some()).then(|| "its last run failed".to_owned())
            })
            .unwrap_or_else(|| format!("{} is degraded", named(w)));
        return Some(Why {
            detail: format!("{}: {short}.", named(w)),
            short,
            failed: true,
            source: Source::Workload,
        });
    }
    let w = workloads
        .iter()
        .find(|w| w.health == Some(Health::Progressing))?;
    let short = short_of_pods(w)
        .or_else(|| {
            (fact(w, &["External address"]) == Some("Pending"))
                .then(|| "waits for an external address".to_owned())
        })
        .unwrap_or_else(|| format!("{} is starting", named(w)));
    Some(Why {
        detail: format!("{}: {short}.", named(w)),
        short,
        failed: false,
        source: Source::Workload,
    })
}

/// Its template's readiness check, which does not hold yet, or what the
/// controller says it waits for otherwise; never the expression.
fn readiness(conditions: &[Condition]) -> Why {
    let waiting = [RENDERED, READY]
        .iter()
        .filter_map(|t| failing(conditions, t))
        .find(|c| c.reason != "NotReady" && c.reason != "NotRendered");
    match waiting {
        Some(c) if c.reason == "WaitingForValue" => Why {
            short: "waits for a value".to_owned(),
            detail: sentence(
                &c.message,
                "A manifest reads a value that does not exist yet; the Kubernetes tab says which",
            ),
            failed: false,
            source: Source::Controller,
        },
        _ => Why {
            short: "not ready yet".to_owned(),
            detail:
                "Its template's readiness check does not hold yet; the Kubernetes tab shows it."
                    .to_owned(),
            failed: false,
            source: Source::Readiness,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workloads::Fact;
    use serde_json::json;

    fn condition(type_: &str, status: &str, reason: &str, message: &str) -> Condition {
        Condition {
            type_: type_.to_owned(),
            status: status.to_owned(),
            reason: reason.to_owned(),
            message: message.to_owned(),
            last_transition_time: "2026-12-26T10:00:00Z".to_owned(),
        }
    }

    /// The conditions of an instance whose objects are applied and whose
    /// template's readiness check does not hold.
    fn rendered() -> Vec<Condition> {
        vec![
            condition(
                REQUIREMENTS_MET,
                "True",
                "RequirementsMet",
                "no CRD is required",
            ),
            condition(RENDERED, "True", "Rendered", "applied 2 objects"),
            condition(
                READY,
                "False",
                "NotReady",
                "${has(app.status.availableReplicas) && app.status.availableReplicas >= 1} does not hold yet",
            ),
        ]
    }

    fn dependency(name: &str, ready: bool) -> Dependency {
        Dependency {
            slot: "db".to_owned(),
            entry: None,
            kind: "ToyDb".to_owned(),
            name: name.to_owned(),
            namespace: None,
            crd: None,
            ready,
            readable: true,
        }
    }

    fn deployment(health: Health, ready: &str) -> Workload {
        Workload {
            kind: "Deployment".to_owned(),
            name: "web".to_owned(),
            via: None,
            health: Some(health),
            facts: vec![Fact {
                label: "Replicas".to_owned(),
                value: ready.to_owned(),
                detail: None,
                href: None,
                state: None,
            }],
        }
    }

    fn pod(status: Value) -> DynamicObject {
        serde_json::from_value(json!({
            "apiVersion": "v1",
            "kind": "Pod",
            "metadata": {"name": "web-7d9f-x2x4q", "namespace": "shop"},
            "status": status,
        }))
        .expect("a pod")
    }

    fn of(
        state: State,
        conditions: &[Condition],
        dependencies: &[Dependency],
        workloads: &[Workload],
        pods: &[&DynamicObject],
    ) -> Option<Why> {
        why(&Facts {
            state,
            conditions,
            dependencies,
            workloads,
            pods,
        })
    }

    /// No reason, or the words of one.
    fn short(why: Option<Why>) -> Option<(String, bool, Source)> {
        why.map(|w| (w.short, w.failed, w.source))
    }

    #[test]
    fn a_workload_whose_pods_a_quota_refuses_is_over_the_namespaces_quota() {
        let refusing = |message: &str| {
            let mut w = deployment(Health::Degraded, "0 of 1 ready");
            w.facts.push(Fact {
                label: CANNOT_CREATE_PODS.to_owned(),
                value: message.to_owned(),
                detail: None,
                href: None,
                state: None,
            });
            w
        };
        let quota = "pods \"web-7d9f-x2x4q\" is forbidden: exceeded quota: appbahn, requested: requests.memory=1Gi, used: requests.memory=8Gi, limited: requests.memory=8Gi";
        let why = of(State::Rendered, &rendered(), &[], &[refusing(quota)], &[]).expect("a reason");
        assert_eq!(
            (why.short.as_str(), why.failed, why.source),
            ("over the namespace's quota", true, Source::Workload)
        );
        assert_eq!(
            why.detail,
            format!("Deployment web cannot create its pods: {quota}.")
        );
        // Refused for another reason, it says only that.
        let other = of(
            State::Rendered,
            &rendered(),
            &[],
            &[refusing("pods \"web\" is forbidden: violates PodSecurity")],
            &[],
        );
        assert_eq!(
            short(other),
            Some(("cannot create its pods".to_owned(), true, Source::Workload))
        );
    }

    #[test]
    fn a_ready_instance_has_no_reason_and_one_the_controller_has_not_seen_waits_for_it() {
        let ready = [condition(READY, "True", "Ready", "every object is applied")];
        assert_eq!(of(State::Ready, &ready, &[], &[], &[]), None);
        assert_eq!(
            short(of(State::Pending, &[], &[], &[], &[])),
            Some((
                "waits for the controller".to_owned(),
                false,
                Source::Controller
            ))
        );
    }

    #[test]
    fn a_failure_the_controller_reports_comes_first_in_words_with_its_message() {
        let mut conditions = rendered();
        conditions[1] = condition(
            RENDERED,
            "False",
            "ApplyFailed",
            "the API server refused Deployment web: spec.replicas: Invalid value: -1",
        );
        let why = of(
            State::Failed,
            &conditions,
            &[dependency("orders-db", false)],
            &[],
            &[],
        )
        .expect("a reason");
        assert_eq!(why.short, "Kubernetes refused an object");
        assert_eq!(
            why.detail,
            "The API server refused Deployment web: spec.replicas: Invalid value: -1."
        );
        assert!(why.failed);
        assert_eq!(why.source, Source::Controller);

        // A reason the UI does not know reads as words.
        conditions[1] = condition(RENDERED, "False", "SomethingNew", "");
        assert_eq!(
            short(of(State::Failed, &conditions, &[], &[], &[])),
            Some(("something new".to_owned(), true, Source::Controller))
        );
    }

    #[test]
    fn a_template_s_own_condition_says_what_failed_or_what_is_under_way() {
        let mut conditions = rendered();
        conditions.push(condition(
            "Building",
            "True",
            "Building",
            "GitImage builds https://git.example/shop at main: cloning",
        ));
        let why = of(
            State::Rendered,
            &conditions,
            &[],
            &[deployment(Health::Progressing, "0 of 1 ready")],
            &[],
        )
        .expect("a reason");
        assert_eq!(
            (why.short.as_str(), why.failed, why.source),
            ("building", false, Source::Template)
        );
        assert_eq!(
            why.detail,
            "GitImage builds https://git.example/shop at main: cloning."
        );

        conditions.push(condition(
            "BuildFailed",
            "True",
            "BuildFailed",
            "git clone failed: authentication required",
        ));
        let why = of(
            State::Rendered,
            &conditions,
            &[dependency("orders-db", false)],
            &[],
            &[],
        )
        .expect("a reason");
        assert_eq!(
            (why.short.as_str(), why.failed, why.source),
            ("build failed", true, Source::Template)
        );
        assert_eq!(why.detail, "Git clone failed: authentication required.");

        // A note, such as SingleWriter, says nothing about readiness.
        let notes = [
            rendered(),
            vec![condition(
                "SingleWriter",
                "True",
                "SingleWriter",
                "a ReadWriteOnce volume is mounted",
            )],
        ]
        .concat();
        assert_eq!(
            short(of(State::Rendered, &notes, &[], &[], &[])).map(|w| w.2),
            Some(Source::Readiness)
        );
    }

    #[test]
    fn a_missing_crd_says_an_operator_is_missing() {
        let conditions = [condition(
            REQUIREMENTS_MET,
            "False",
            "MissingRequirement",
            "the CRD of clusters.postgresql.cnpg.io is not installed; install its operator",
        )];
        let why = of(State::Waiting, &conditions, &[], &[], &[]).expect("a reason");
        assert_eq!(why.short, "needs an operator that is not installed");
        assert_eq!(
            why.detail,
            "The CRD of clusters.postgresql.cnpg.io is not installed; install its operator."
        );
        assert!(!why.failed);
    }

    #[test]
    fn an_instance_waits_for_the_resource_that_fills_its_slot() {
        let conditions = [
            condition(REQUIREMENTS_MET, "True", "RequirementsMet", ""),
            condition(
                DEPENDENCIES_READY,
                "False",
                "DependencyNotReady",
                "orders-db is not Ready",
            ),
            condition(RENDERED, "False", "NotRendered", ""),
        ];
        let why = of(
            State::Failed,
            &conditions,
            &[dependency("cache", true), dependency("orders-db", false)],
            &[deployment(Health::Progressing, "0 of 1 ready")],
            &[],
        )
        .expect("a reason");
        assert_eq!(why.short, "waits for orders-db to be Ready");
        assert_eq!(
            why.detail,
            "orders-db, which fills its slot db, is not Ready yet."
        );
        assert_eq!((why.failed, why.source), (false, Source::Dependency));

        // A slot not filled at all, which no dependency lists.
        let conditions = [condition(
            REQUIREMENTS_MET,
            "False",
            "WaitingForDependencies",
            "the slot \"db\" is not filled",
        )];
        let why = of(State::Waiting, &conditions, &[], &[], &[]).expect("a reason");
        assert_eq!(why.short, "waits for its dependencies");
        assert_eq!(why.detail, "The slot \"db\" is not filled.");
    }

    #[test]
    fn a_container_that_cannot_run_says_why_in_words() {
        let pull = pod(json!({
            "phase": "Pending",
            "containerStatuses": [{
                "name": "app",
                "restartCount": 0,
                "state": {"waiting": {
                    "reason": "ImagePullBackOff",
                    "message": "Back-off pulling image \"registry.invalid/appbahn-e2e/missing:1\"",
                }},
            }],
        }));
        let why = of(
            State::Rendered,
            &rendered(),
            &[],
            &[deployment(Health::Progressing, "0 of 1 ready")],
            &[&pull],
        )
        .expect("a reason");
        assert_eq!(why.short, "image cannot be pulled");
        assert_eq!(
            why.detail,
            "Pod web-7d9f-x2x4q, container app: Back-off pulling image \"registry.invalid/appbahn-e2e/missing:1\"."
        );
        assert_eq!((why.failed, why.source), (true, Source::Workload));
        assert!(!why.detail.contains("${"));

        let crash = pod(json!({"containerStatuses": [{
            "name": "app", "state": {"waiting": {"reason": "CrashLoopBackOff"}}}]}));
        assert_eq!(
            short(of(State::Rendered, &rendered(), &[], &[], &[&crash])).map(|w| w.0),
            Some("keeps crashing".to_owned())
        );
    }

    #[test]
    fn a_workload_counts_its_ready_pods_and_a_missing_one_says_so() {
        let why = of(
            State::Rendered,
            &rendered(),
            &[],
            &[deployment(Health::Progressing, "0 of 1 ready")],
            &[],
        )
        .expect("a reason");
        assert_eq!(
            (why.short.as_str(), why.failed, why.source),
            ("0 of 1 pods ready", false, Source::Workload)
        );
        assert_eq!(why.detail, "Deployment web: 0 of 1 pods ready.");

        let why = of(
            State::Rendered,
            &rendered(),
            &[],
            &[
                deployment(Health::Progressing, "0 of 2 ready"),
                Workload {
                    kind: "Service".to_owned(),
                    name: "web".to_owned(),
                    via: None,
                    health: Some(Health::Missing),
                    facts: Vec::new(),
                },
            ],
            &[],
        )
        .expect("a reason");
        assert_eq!(
            (why.short.as_str(), why.failed),
            ("Service web is missing", true)
        );
    }

    #[test]
    fn otherwise_the_readiness_check_is_named_never_its_expression() {
        let why = of(
            State::Rendered,
            &rendered(),
            &[],
            &[deployment(Health::Healthy, "1 of 1 ready")],
            &[],
        )
        .expect("a reason");
        assert_eq!(
            (why.short.as_str(), why.failed, why.source),
            ("not ready yet", false, Source::Readiness)
        );
        assert!(!why.detail.contains("${"), "{}", why.detail);

        // A value a manifest waits for, whose message holds an expression.
        let conditions = [
            condition(
                RENDERED,
                "False",
                "WaitingForValue",
                "manifest app reads ${db.status.host}, which does not exist yet",
            ),
            condition(READY, "False", "NotRendered", ""),
        ];
        let why = of(State::Waiting, &conditions, &[], &[], &[]).expect("a reason");
        assert_eq!(why.short, "waits for a value");
        assert!(!why.detail.contains("${"), "{}", why.detail);
    }
}
