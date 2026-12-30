//! A namespace's instances, of every generated kind, with their state, as
//! one person may see them: an instance shows when the person may list its
//! kind in that namespace. Each comes with the resources it uses, the grants
//! and claims that share it, the workloads it rendered and its volumes, its
//! outputs as its template's hints show them, and the values of its
//! template's list columns.

use std::collections::BTreeMap;
use std::sync::Arc;

use appbahn_api::{
    DependencyStatus, GROUP, OutputHint, OutputStatus, READY, RENDERED, RenderedObject,
    ResourceClaim, ResourceGrant, ResourceTemplate, Ui, VolumeStatus, is_ready,
};
use kube::ResourceExt;
use kube::api::DynamicObject;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::access::{Action, Question};
use crate::status::{Condition, Dependency, State};
use crate::volumes::{self, Volume};
use crate::workloads::{self, Around, Found, Node, Tree, Workload};

/// One instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub name: String,
    pub kind: String,
    /// The kind's CRD name, `<plural>.<group>`.
    pub crd: String,
    /// The template the kind comes from.
    pub template: String,
    /// The template version that last rendered it, empty until then.
    pub template_version: String,
    pub state: State,
    /// When it was created, in RFC 3339.
    pub created: String,
    /// Its `metadata.generation`; null when it has none.
    #[schema(required)]
    pub generation: Option<i64>,
    /// The generation the controller last reported on; null until then.
    #[schema(required)]
    pub observed_generation: Option<i64>,
    pub conditions: Vec<Condition>,
    /// The objects it rendered: kind, name, manifest id and, for a manifest
    /// with `forEach`, the key of the item.
    pub objects: Vec<RenderedObject>,
    /// Its outputs, with the values of those that are not secret, in the
    /// order its template's hints give.
    pub outputs: Vec<Output>,
    /// The values of its template's list columns, in order, which
    /// `kubectl get` prints too.
    pub columns: Vec<Cell>,
    /// Its volumes: each claim it renders, as its status lists them with
    /// their requested and actual capacity, StorageClass and
    /// PersistentVolume, and each claim the objects it rendered own, such
    /// as an operator's; read live, with their access modes and phase, as
    /// far as the person may list claims.
    pub volumes: Vec<Volume>,
    /// The permission the person lacks to see its claims live, and those
    /// it did not render, such as `list persistentvolumeclaims in shop`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volumes_denied: Option<String>,
    /// The Secret holding the outputs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding_secret: Option<String>,
    /// Whether the person may read the secret outputs, when it has some.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reveal: Option<Reveal>,
    /// The resources it uses: what fills each of its slots.
    pub dependencies: Vec<Dependency>,
    /// The `ResourceGrant`s that let other namespaces use it, as far as the
    /// person may list them.
    pub grants: Vec<Grant>,
    /// The `ResourceClaim`s on it: each other namespace's instance that
    /// holds a tenant of it, as far as the person may list them.
    pub claims: Vec<Claim>,
    /// The permission the person lacks to see its grants, such as
    /// `list resourcegrants.appbahn.cloud in data`, for an instance that can
    /// be shared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grants_denied: Option<String>,
    /// The permission the person lacks to see its claims, likewise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claims_denied: Option<String>,
    /// The workloads it rendered, and those the objects it rendered own,
    /// each of a common kind but claims, which are among its volumes, read
    /// live, as far as the person may list their kinds.
    pub workloads: Vec<Workload>,
    /// The permissions the person lacks to see some of its workloads, or
    /// their certificates, such as `list deployments.apps in shop`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub workloads_denied: Vec<String>,
    /// Its `deletionPolicy`: `Retain` or `Delete`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deletion_policy: Option<String>,
    /// The instances that use it, as its status lists them: deleting it
    /// waits until none does.
    pub used_by: Vec<Consumer>,
    /// Whether the person may change its parameters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<Action>,
    /// Whether the person may delete it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete: Option<Action>,
    /// Why it is not ready, in words; null when it is.
    #[schema(required)]
    pub why: Option<crate::why::Why>,
}

/// An instance that uses another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Consumer {
    pub kind: String,
    pub name: String,
    /// Its namespace, when it is another's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
}

/// One output, as the instance's view shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Output {
    /// The key, such as `host`.
    pub name: String,
    /// Its label, from its template's hint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether the value is secret: it is only in the binding Secret.
    pub secret: bool,
    /// The value, for a key that is not secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Whether it shows masked until a click: a secret one, one without a
    /// hint, and one its hint masks.
    pub masked: bool,
    /// Whether it has a button that copies its value.
    pub copy: bool,
    /// Whether a value that is an `http` or `https` URL shows as a link.
    pub link: bool,
}

/// One column of the instance list for an instance: its name, and the
/// value of the parameter it shows, as `kubectl get` prints it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Cell {
    pub name: String,
    /// The value; null when the instance's spec has none.
    #[schema(required)]
    pub value: Option<String>,
}

/// The outputs of a status as hints show them: by their `order`, then
/// those without one, each by key.
fn outputs(status: &Value, ui: Option<&Ui>) -> Vec<Output> {
    let hint = |name: &str| ui.and_then(|ui| ui.outputs.get(name));
    let mut outputs: Vec<(Option<&OutputHint>, OutputStatus)> = OutputStatus::from_status(status)
        .into_iter()
        .map(|o| (hint(&o.name), o))
        .collect();
    outputs.sort_by(|(a, x), (b, y)| {
        let order = |h: &Option<&OutputHint>| h.and_then(|h| h.order);
        match (order(a), order(b)) {
            (Some(i), Some(j)) => i.cmp(&j),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
        .then_with(|| x.name.cmp(&y.name))
    });
    outputs
        .into_iter()
        .map(|(hint, o)| Output {
            label: hint.and_then(|h| h.label.clone()),
            masked: o.secret || hint.is_none_or(|h| h.masked == Some(true)),
            copy: hint.is_some_and(|h| h.copy),
            link: hint.is_some_and(|h| h.link),
            name: o.name,
            secret: o.secret,
            value: o.value,
        })
        .collect()
}

/// The values of the columns `ui` defines for an instance whose spec is
/// `spec`: a string as it is, any other value as JSON, as `kubectl get`
/// prints it.
fn cells(spec: &Value, ui: Option<&Ui>) -> Vec<Cell> {
    ui.into_iter()
        .flat_map(|ui| &ui.columns)
        .map(|column| {
            let value = column.parameter().and_then(|path| {
                path.iter()
                    .try_fold(spec, |node, part| node.get(*part))
                    .filter(|v| !v.is_null())
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
            });
            Cell {
                name: column.name.trim().to_owned(),
                value,
            }
        })
        .collect()
}

/// A `ResourceGrant` that lets other namespaces use an instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub name: String,
    /// Its targets as written: a namespace's name, or a label selector
    /// such as `team=shop`.
    pub to: Vec<String>,
    /// The namespaces it admits now: those it names, and those whose labels
    /// a selector matches, sorted.
    pub namespaces: Vec<String>,
}

/// A `ResourceClaim` on an instance: one consumer's tenant of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Claim {
    pub name: String,
    /// The consumer's namespace.
    pub namespace: String,
    /// The consumer's kind.
    pub kind: String,
    /// The consumer's name.
    pub consumer: String,
    /// The slot the consumer fills with the instance.
    pub slot: String,
    /// Whether its tenant is ready.
    pub ready: bool,
    /// Why its tenant is not ready, when it says.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
}

/// What the instances are read against besides their own kind: other
/// instances, grants, claims, namespaces, and the workloads and
/// Certificates they rendered or own.
pub trait Related {
    /// The CRD names of the generated kinds named `kind`, as several
    /// groups may have a kind of one name: the likeliest to fill a slot
    /// first.
    fn crds_of(&self, kind: &str) -> Vec<String>;
    /// An instance of the kind generated as `crd`.
    fn instance(&self, crd: &str, namespace: &str, name: &str) -> Option<Arc<DynamicObject>>;
    /// The `ResourceGrant`s in `namespace`.
    fn grants(&self, namespace: &str) -> Vec<Arc<ResourceGrant>>;
    /// The `ResourceClaim`s in `namespace`.
    fn claims(&self, namespace: &str) -> Vec<Arc<ResourceClaim>>;
    /// Every namespace, with its labels.
    fn namespace_labels(&self) -> BTreeMap<String, BTreeMap<String, String>>;
    /// The objects in `namespace` the walk down an instance's owner
    /// references may reach.
    fn nodes(&self, namespace: &str) -> Vec<Node>;
    /// The reclaim policy of the PersistentVolume `volume`, such as
    /// `Retain`, when the cluster holds it.
    fn reclaim_policy(&self, _volume: &str) -> Option<String> {
        None
    }
    /// cert-manager's Certificates in `namespace`; none when cert-manager
    /// is not installed.
    fn certificates(&self, namespace: &str) -> Option<Vec<Arc<DynamicObject>>>;
    /// The plural of a custom kind templates render, once its objects are
    /// in: an object of it that is not there is missing.
    fn rendered_plural(&self, _group: &str, _kind: &str) -> Option<String> {
        None
    }
    /// The events in `namespace`.
    fn events(&self, _namespace: &str) -> Vec<Arc<k8s_openapi::api::core::v1::Event>> {
        Vec::new()
    }
}

/// Whether the person may reveal an instance's secret outputs: read its
/// binding Secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Reveal {
    pub allowed: bool,
    /// The permission it takes, such as `get secrets/shop-db-toy-binding in shop`.
    pub permission: String,
}

/// One generated kind the cache follows, and its instances.
pub struct Kind<'a> {
    /// `<plural>.<group>`.
    pub crd: &'a str,
    pub template: Option<&'a ResourceTemplate>,
    pub instances: Vec<std::sync::Arc<DynamicObject>>,
}

/// The question that decides whether a person sees a kind's instances in a
/// namespace.
pub fn question(crd: &str, namespace: &str) -> Question {
    let (plural, group) = crd.split_once('.').unwrap_or((crd, ""));
    Question::object("list", group, plural, namespace, "")
}

/// The question that decides whether a person may reveal an instance's
/// secret outputs: reading its binding Secret.
pub fn reveal_question(namespace: &str, binding_secret: &str) -> Question {
    Question::object("get", "", "secrets", namespace, binding_secret)
}

/// The question that decides whether a person sees the grants, or the
/// claims, in a namespace: `resource` is `resourcegrants` or
/// `resourceclaims`.
pub fn sharing_question(resource: &str, namespace: &str) -> Question {
    Question::object("list", GROUP, resource, namespace, "")
}

/// The question that decides whether the picker lists every namespace.
pub fn namespaces_question() -> Question {
    Question::cluster("list", "", "namespaces")
}

/// Whether an instance that rendered `objects` and shows `found` has hosts
/// whose certificates its workloads show: it rendered a Certificate, or
/// shows an Ingress.
fn has_certificates(objects: &[RenderedObject], found: &[Found<'_>]) -> bool {
    let (group, _, kind, _) = workloads::CERTIFICATE;
    found.iter().any(|f| f.ingress().is_some())
        || objects.iter().any(|o| o.group() == group && o.kind == kind)
}

/// The questions that decide which workloads of the instances of `kinds`
/// in `namespace` a person sees, of which `tree` holds the objects: listing
/// each kind of workload they rendered or own, and, when cert-manager is
/// installed, `Certificate`s. Pass [`list`] the same `tree`, so an object
/// that arrives while they are answered cannot show unasked.
pub fn workload_questions(
    namespace: &str,
    kinds: &[Kind<'_>],
    tree: &Tree,
    certificates: bool,
) -> Vec<Question> {
    let mut questions = Vec::new();
    let mut ask = |q: Question| {
        if !questions.contains(&q) {
            questions.push(q);
        }
    };
    for kind in kinds {
        for i in &kind.instances {
            if i.namespace().as_deref() != Some(namespace) {
                continue;
            }
            let objects = RenderedObject::from_status(&i.data["status"]);
            let found = workloads::walk(&objects, tree);
            for f in &found {
                ask(f.shape().question(namespace));
            }
            if !workloads::pods(&objects, tree).is_empty() {
                ask(workloads::pod_question(namespace));
            }
            if certificates && has_certificates(&objects, &found) {
                ask(workloads::certificate_question(namespace));
            }
            // Why a StatefulSet cannot create its pods is in the events.
            if found.iter().any(|f| f.shape().kind == "StatefulSet") {
                ask(crate::panel::events_question(namespace));
            }
        }
    }
    questions
}

/// The instances of `kinds` in `namespace`, read against `related`, sorted
/// by kind name, then CRD, then name, so each kind's instances are adjacent
/// even when two groups have a kind of one name. Their workloads, pods and
/// volumes are those of `tree`, as far as a person sees them who answered
/// the [`workload_questions`] of the same `tree` with `answers`, each
/// permission to whether they have it. A permission they were not asked
/// about counts as one they lack, without naming it.
pub fn list<'a>(
    namespace: &str,
    kinds: impl IntoIterator<Item = Kind<'a>>,
    related: &impl Related,
    tree: &Tree,
    answers: &BTreeMap<String, bool>,
) -> Vec<Instance> {
    let mut out: Vec<Instance> = kinds
        .into_iter()
        .flat_map(|kind| {
            kind.instances
                .iter()
                .filter(|i| i.namespace().as_deref() == Some(namespace))
                .map(|i| instance(&kind, i, related, tree, answers))
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort_by(|a, b| (&a.kind, &a.crd, &a.name).cmp(&(&b.kind, &b.crd, &b.name)));
    out
}

/// What fills the instance's slots, as its status lists them, each with its
/// readiness now: a resource the cache holds that is not Ready shows so
/// before the controller reports it.
fn dependencies(namespace: &str, status: &Value, related: &impl Related) -> Vec<Dependency> {
    DependencyStatus::from_status(status)
        .into_iter()
        .map(|d| {
            let at = d.namespace.as_deref().unwrap_or(namespace);
            // The kind whose instance of that name exists, else the
            // likeliest one.
            let crds = related.crds_of(&d.kind);
            let found = crds
                .iter()
                .find_map(|crd| Some((crd.clone(), related.instance(crd, at, &d.name)?)));
            let crd = found
                .as_ref()
                .map(|(crd, _)| crd.clone())
                .or_else(|| crds.first().cloned());
            let ready_now = found.is_none_or(|(_, o)| is_ready(&o.data));
            Dependency {
                slot: d.slot,
                entry: d.entry,
                kind: d.kind,
                name: d.name,
                namespace: d.namespace,
                crd,
                ready: d.ready && ready_now,
                readable: false,
            }
        })
        .collect()
}

/// The grants in the instance's namespace that name it, with the
/// namespaces each admits.
fn grants(namespace: &str, kind: &str, name: &str, related: &impl Related) -> Vec<Grant> {
    let labels = related.namespace_labels();
    related
        .grants(namespace)
        .iter()
        .filter(|g| g.spec.resource.kind == kind && g.spec.resource.name == name)
        .map(|g| {
            let mut admitted: Vec<String> = g
                .spec
                .to
                .iter()
                .flat_map(|t| match &t.namespace {
                    Some(named) => vec![named.clone()],
                    None => labels
                        .iter()
                        .filter(|(n, l)| *n != namespace && t.matches(n, l))
                        .map(|(n, _)| n.clone())
                        .collect(),
                })
                .collect();
            admitted.sort();
            admitted.dedup();
            Grant {
                name: g.name_any(),
                to: g.spec.to.iter().map(|t| t.describe()).collect(),
                namespaces: admitted,
            }
        })
        .collect()
}

/// The claims in the instance's namespace on it.
fn claims(namespace: &str, kind: &str, name: &str, related: &impl Related) -> Vec<Claim> {
    related
        .claims(namespace)
        .iter()
        .filter(|c| c.spec.resource.kind == kind && c.spec.resource.name == name)
        .map(|c| {
            let ready = c
                .status
                .as_ref()
                .and_then(|s| s.conditions.iter().find(|c| c.type_ == READY));
            Claim {
                name: c.name_any(),
                namespace: c.spec.consumer.namespace.clone(),
                kind: c.spec.consumer.kind.clone(),
                consumer: c.spec.consumer.name.clone(),
                slot: c.spec.consumer.slot.clone(),
                ready: ready.is_some_and(|r| r.status == "True"),
                message: ready
                    .filter(|r| r.status != "True")
                    .map(|r| r.message.clone())
                    .unwrap_or_default(),
            }
        })
        .collect()
}

/// Whether the person answered yes to `question`: one they were not asked
/// counts as one they lack.
fn granted(answers: &BTreeMap<String, bool>, question: &Question) -> bool {
    answers.get(&question.permission()) == Some(&true)
}

/// Whether the person answered no to `question`, so its permission is one
/// to name as lacking; one they were not asked is lacking without a name.
fn refused(answers: &BTreeMap<String, bool>, question: &Question) -> bool {
    answers.get(&question.permission()) == Some(&false)
}

/// The workloads among `found`, what the walk from `objects`, the
/// instance's, found, but its claims, of the kinds the person answered yes
/// to listing, and the permissions they answered no to for the others.
fn workloads(
    namespace: &str,
    objects: &[RenderedObject],
    found: &[Found<'_>],
    related: &impl Related,
    answers: &BTreeMap<String, bool>,
) -> (Vec<Workload>, Vec<String>) {
    let mut lacking: Vec<String> = Vec::new();
    let ingresses: Vec<&str> = found.iter().filter_map(Found::ingress).collect();
    let certificates = related.certificates(namespace).and_then(|all| {
        let question = workloads::certificate_question(namespace);
        if granted(answers, &question) {
            return Some(workloads::certificates_of(all, objects, &ingresses));
        }
        if refused(answers, &question) && has_certificates(objects, found) {
            lacking.push(question.permission());
        }
        None
    });
    let refused_pods = if granted(answers, &crate::panel::events_question(namespace)) {
        workloads::refused_pods(&related.events(namespace))
    } else {
        BTreeMap::new()
    };
    let around = Around {
        certificates,
        refused_pods,
    };
    let mut shown = Vec::new();
    for f in found.iter().filter(|f| f.claim().is_none()) {
        let question = f.shape().question(namespace);
        if granted(answers, &question) {
            shown.push(f.read(&around));
        } else if refused(answers, &question) {
            let permission = question.permission();
            if !lacking.contains(&permission) {
                lacking.push(permission);
            }
        }
    }
    (shown, lacking)
}

/// The volumes of an instance whose status is `status` and whose walk found
/// `found`, and the permission the person lacks to see them live, when
/// the walk found a claim.
fn volumes(
    namespace: &str,
    status: &Value,
    found: &[Found<'_>],
    related: &impl Related,
    answers: &BTreeMap<String, bool>,
) -> (Vec<Volume>, Option<String>) {
    let question = workloads::claim_question(namespace);
    let live = granted(answers, &question);
    let lacking = (refused(answers, &question) && found.iter().any(|f| f.claim().is_some()))
        .then(|| question.permission());
    let mut volumes = volumes::of(VolumeStatus::from_status(status), found, live);
    if live {
        for volume in &mut volumes {
            volume.retained = volume
                .volume
                .as_deref()
                .and_then(|v| related.reclaim_policy(v))
                .map(|p| p == "Retain");
        }
    }
    (volumes, lacking)
}

/// Where an instance is, from its conditions and whether the controller
/// reported on its current generation.
pub fn state(object: &DynamicObject) -> State {
    let status = &object.data["status"];
    let observed = status["observedGeneration"].as_i64();
    if observed.is_none() || observed < object.metadata.generation {
        return State::Pending;
    }
    let find = |t: &str| crate::workloads::condition(&object.data, t);
    let field = |c: &Value, f: &str| c[f].as_str().unwrap_or_default().to_owned();
    match (find(RENDERED), find(READY)) {
        (_, Some(r)) if r["status"] == "True" => State::Ready,
        (Some(r), _) if r["status"] == "True" => State::Rendered,
        (Some(r), _)
            if [
                "WaitingForValue",
                "RequirementsNotMet",
                "WaitingForDependencies",
            ]
            .contains(&field(r, "reason").as_str()) =>
        {
            State::Waiting
        }
        (Some(r), _) if r["status"] == "False" => State::Failed,
        _ => State::Pending,
    }
}

fn instance(
    kind: &Kind<'_>,
    object: &DynamicObject,
    related: &impl Related,
    tree: &Tree,
    answers: &BTreeMap<String, bool>,
) -> Instance {
    let status = object.data["status"].clone();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let conditions: Vec<Condition> = status["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| Condition {
            type_: text(&c["type"]),
            status: text(&c["status"]),
            reason: text(&c["reason"]),
            message: text(&c["message"]),
            last_transition_time: text(&c["lastTransitionTime"]),
        })
        .collect();
    let generation = object.metadata.generation;
    let observed_generation = status["observedGeneration"].as_i64();
    let state = state(object);
    let template = match status["template"].as_str() {
        Some(t) => t.to_owned(),
        None => kind.template.map(|t| t.name_any()).unwrap_or_default(),
    };
    let namespace = object.namespace().unwrap_or_default();
    let name = object.name_any();
    let kind_name = object
        .types
        .as_ref()
        .map(|t| t.kind.clone())
        .or_else(|| kind.template.map(|t| t.spec.crd.kind.clone()))
        .unwrap_or_default();
    let objects = RenderedObject::from_status(&status);
    let ui = kind.template.and_then(|t| t.spec.ui.as_ref());
    let outputs = outputs(&status, ui);
    let columns = cells(&object.data["spec"], ui);
    let found = workloads::walk(&objects, tree);
    let (workloads, workloads_denied) = workloads(&namespace, &objects, &found, related, answers);
    let (volumes, volumes_denied) = volumes(&namespace, &status, &found, related, answers);
    let dependencies = dependencies(&namespace, &status, related);
    let pods = if granted(answers, &workloads::pod_question(&namespace)) {
        workloads::pods(&objects, tree)
    } else {
        Vec::new()
    };
    let why = crate::why::why(&crate::why::Facts {
        state,
        conditions: &conditions,
        dependencies: &dependencies,
        workloads: &workloads,
        pods: &pods,
    });
    Instance {
        why,
        dependencies,
        grants: grants(&namespace, &kind_name, &name, related),
        claims: claims(&namespace, &kind_name, &name, related),
        grants_denied: None,
        claims_denied: None,
        workloads,
        workloads_denied,
        name,
        kind: kind_name,
        crd: kind.crd.to_owned(),
        template,
        template_version: text(&status["templateVersion"]),
        state,
        created: object
            .metadata
            .creation_timestamp
            .as_ref()
            .map(|t| t.0.to_string())
            .unwrap_or_default(),
        generation,
        observed_generation,
        conditions,
        objects,
        outputs,
        columns,
        volumes,
        volumes_denied,
        binding_secret: status["bindingSecret"].as_str().map(str::to_owned),
        reveal: None,
        deletion_policy: object.data["spec"]["deletionPolicy"]
            .as_str()
            .map(str::to_owned),
        used_by: status["usedBy"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| Consumer {
                kind: text(&c["kind"]),
                name: text(&c["name"]),
                namespace: c["namespace"].as_str().map(str::to_owned),
            })
            .collect(),
        edit: None,
        delete: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A stand-in for the cache.
    #[derive(Default)]
    struct World {
        crds: BTreeMap<String, Vec<String>>,
        instances: Vec<(String, Arc<DynamicObject>)>,
        grants: Vec<Arc<ResourceGrant>>,
        claims: Vec<Arc<ResourceClaim>>,
        namespaces: BTreeMap<String, BTreeMap<String, String>>,
        /// The rendered workloads, with their kinds.
        workloads: Vec<(&'static str, Arc<DynamicObject>)>,
        /// cert-manager's Certificates, when it is installed.
        certificates: Option<Vec<Arc<DynamicObject>>>,
        /// The reclaim policy of each PersistentVolume, by name.
        reclaim: BTreeMap<String, String>,
    }

    impl Related for World {
        fn crds_of(&self, kind: &str) -> Vec<String> {
            self.crds.get(kind).cloned().unwrap_or_default()
        }
        fn instance(&self, crd: &str, namespace: &str, name: &str) -> Option<Arc<DynamicObject>> {
            self.instances
                .iter()
                .find(|(c, i)| {
                    c == crd && i.namespace().as_deref() == Some(namespace) && i.name_any() == name
                })
                .map(|(_, i)| i.clone())
        }
        fn grants(&self, namespace: &str) -> Vec<Arc<ResourceGrant>> {
            self.grants
                .iter()
                .filter(|g| g.namespace().as_deref() == Some(namespace))
                .cloned()
                .collect()
        }
        fn claims(&self, namespace: &str) -> Vec<Arc<ResourceClaim>> {
            self.claims
                .iter()
                .filter(|c| c.namespace().as_deref() == Some(namespace))
                .cloned()
                .collect()
        }
        fn namespace_labels(&self) -> BTreeMap<String, BTreeMap<String, String>> {
            self.namespaces.clone()
        }
        fn nodes(&self, namespace: &str) -> Vec<Node> {
            self.workloads
                .iter()
                .filter(|(_, o)| o.namespace().as_deref() == Some(namespace))
                .map(|(kind, o)| workloads::test_node(kind, o.clone()))
                .collect()
        }
        fn reclaim_policy(&self, volume: &str) -> Option<String> {
            self.reclaim.get(volume).cloned()
        }
        fn certificates(&self, namespace: &str) -> Option<Vec<Arc<DynamicObject>>> {
            self.certificates.as_ref().map(|all| {
                all.iter()
                    .filter(|c| c.namespace().as_deref() == Some(namespace))
                    .cloned()
                    .collect()
            })
        }
    }

    /// The instances of `kinds` in `shop` for a person who answered yes to
    /// every workload question of `world`'s objects.
    fn listed(kinds: Vec<Kind<'_>>, world: &World) -> Vec<Instance> {
        let tree = Tree::new(world.nodes("shop"));
        let answers = answer(&kinds, &tree, world, &[]);
        list("shop", kinds, world, &tree, &answers)
    }

    /// The answers of a person to the workload questions of `kinds` in
    /// `shop`: no to the permissions in `no`, yes to the others.
    fn answer(
        kinds: &[Kind<'_>],
        tree: &Tree,
        world: &World,
        no: &[&str],
    ) -> BTreeMap<String, bool> {
        workload_questions("shop", kinds, tree, world.certificates.is_some())
            .iter()
            .map(|q| q.permission())
            .map(|p| {
                let allowed = !no.contains(&p.as_str());
                (p, allowed)
            })
            .collect()
    }

    fn from<T: serde::de::DeserializeOwned>(value: Value) -> Arc<T> {
        Arc::new(serde_json::from_value(value).expect("an object"))
    }

    fn object(name: &str, namespace: &str, generation: i64, status: Value) -> Arc<DynamicObject> {
        Arc::new(
            serde_json::from_value(json!({
                "apiVersion": "templates.example.com/v1",
                "kind": "Store",
                "metadata": {
                    "name": name, "namespace": namespace, "generation": generation,
                    "creationTimestamp": "2026-12-06T10:00:00Z",
                },
                "spec": {},
                "status": status,
            }))
            .expect("an object"),
        )
    }

    fn conditions(rendered: (&str, &str), ready: &str) -> Value {
        json!([
            {"type": "Rendered", "status": rendered.0, "reason": rendered.1, "message": "m", "lastTransitionTime": "2026-12-06T10:00:01Z"},
            {"type": "Ready", "status": ready, "reason": "r", "message": "", "lastTransitionTime": "2026-12-06T10:00:01Z"},
        ])
    }

    #[test]
    fn the_state_follows_the_conditions_of_the_current_generation() {
        let status = |generation: i64, rendered: (&str, &str), ready: &str| {
            json!({"observedGeneration": generation, "template": "store", "templateVersion": "1.0.0",
                   "conditions": conditions(rendered, ready)})
        };
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![
                object("a", "shop", 1, status(1, ("True", "Rendered"), "True")),
                object("b", "shop", 1, status(1, ("True", "Rendered"), "False")),
                object(
                    "c",
                    "shop",
                    1,
                    status(1, ("False", "WaitingForValue"), "False"),
                ),
                object(
                    "d",
                    "shop",
                    1,
                    status(1, ("False", "RenderFailed"), "False"),
                ),
                object("e", "shop", 2, status(1, ("True", "Rendered"), "True")),
                object("f", "shop", 1, json!({})),
                object("g", "other", 1, status(1, ("True", "Rendered"), "True")),
                object(
                    "h",
                    "shop",
                    1,
                    status(1, ("False", "RequirementsNotMet"), "False"),
                ),
                object(
                    "i",
                    "shop",
                    1,
                    status(1, ("False", "WaitingForDependencies"), "False"),
                ),
            ],
        };
        let list = listed(vec![kind], &World::default());
        let states: Vec<_> = list.iter().map(|i| (i.name.as_str(), i.state)).collect();
        assert_eq!(
            states,
            [
                ("a", State::Ready),
                ("b", State::Rendered),
                ("c", State::Waiting),
                ("d", State::Failed),
                ("e", State::Pending),
                ("f", State::Pending),
                ("h", State::Waiting),
                ("i", State::Waiting),
            ]
        );
        assert_eq!(list[0].kind, "Store");
        assert_eq!(list[0].template, "store");
        assert_eq!(list[0].template_version, "1.0.0");
        assert_eq!(list[0].created, "2026-12-06T10:00:00Z");
        assert_eq!(list[0].conditions.len(), 2);
    }

    #[test]
    fn kinds_of_one_name_in_two_groups_list_their_instances_apart() {
        let status = || json!({"observedGeneration": 1});
        let zulu = Kind {
            crd: "stores.zulu.example.com",
            template: None,
            instances: vec![object("middle", "shop", 1, status())],
        };
        let alpha = Kind {
            crd: "stores.alpha.example.com",
            template: None,
            instances: vec![
                object("zulu", "shop", 1, status()),
                object("alpha", "shop", 1, status()),
            ],
        };
        let list = listed(vec![zulu, alpha], &World::default());
        let rows: Vec<_> = list
            .iter()
            .map(|i| (i.kind.as_str(), i.crd.as_str(), i.name.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Store", "stores.alpha.example.com", "alpha"),
                ("Store", "stores.alpha.example.com", "zulu"),
                ("Store", "stores.zulu.example.com", "middle"),
            ]
        );
    }

    #[test]
    fn an_instance_lists_the_objects_its_status_names() {
        let mut status = json!({"observedGeneration": 1, "conditions": conditions(("True", "Rendered"), "True")});
        status["objects"] = json!([
            {"apiVersion": "v1", "kind": "ConfigMap", "name": "shop-orders", "manifest": "topics", "key": "orders"},
            {"apiVersion": "v1", "kind": "ConfigMap", "name": "shop-index", "manifest": "index"},
            {"kind": "unreadable"},
        ]);
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("a", "shop", 1, status)],
        };
        let list = listed(vec![kind], &World::default());
        assert_eq!(
            serde_json::to_value(&list[0].objects).expect("json"),
            json!([
                {"apiVersion": "v1", "kind": "ConfigMap", "name": "shop-orders", "manifest": "topics", "key": "orders"},
                {"apiVersion": "v1", "kind": "ConfigMap", "name": "shop-index", "manifest": "index"},
            ])
        );
    }

    #[test]
    fn an_instance_lists_its_volumes() {
        let mut status = json!({"observedGeneration": 1, "conditions": conditions(("True", "Rendered"), "True")});
        status["volumes"] = json!([
            {"claim": "orders-db-1", "requested": "20Gi", "capacity": "10Gi", "storageClass": "fast", "volume": "pv-1"},
            {"claim": "orders-db-2"},
        ]);
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("a", "shop", 1, status)],
        };
        let list = listed(vec![kind], &World::default());
        assert_eq!(
            serde_json::to_value(&list[0].volumes).expect("json"),
            json!([
                {"claim": "orders-db-1", "requested": "20Gi", "capacity": "10Gi", "storageClass": "fast",
                 "accessModes": [], "health": null, "volume": "pv-1"},
                {"claim": "orders-db-2", "accessModes": [], "health": null},
            ])
        );
    }

    #[test]
    fn an_instance_lists_its_outputs_without_secret_values() {
        let mut status = json!({"observedGeneration": 1, "conditions": conditions(("True", "Rendered"), "True")});
        status["bindingSecret"] = json!("a-toy-binding");
        status["outputs"] = json!([
            {"name": "host", "secret": false, "value": "a-server"},
            {"name": "password", "secret": true},
        ]);
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("a", "shop", 1, status)],
        };
        let list = listed(vec![kind], &World::default());
        assert_eq!(list[0].binding_secret.as_deref(), Some("a-toy-binding"));
        assert_eq!(
            serde_json::to_value(&list[0].outputs).expect("json"),
            json!([
                {"name": "host", "secret": false, "value": "a-server", "masked": true, "copy": false, "link": false},
                {"name": "password", "secret": true, "masked": true, "copy": false, "link": false},
            ])
        );
        assert_eq!(
            reveal_question("shop", "a-toy-binding").permission(),
            "get secrets/a-toy-binding in shop"
        );
    }

    fn template_with(ui: Value) -> ResourceTemplate {
        serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceTemplate",
            "metadata": {"name": "store"},
            "spec": {
                "crd": {"group": "templates.example.com", "kind": "Store", "plural": "stores", "version": "v1"},
                "templateVersion": "1.0.0",
                "ui": ui,
            },
        }))
        .expect("a template")
    }

    #[test]
    fn outputs_follow_their_hints_order_and_masking() {
        let status = json!({"observedGeneration": 1, "outputs": [
            {"name": "a", "secret": false, "value": "plain"},
            {"name": "host", "secret": false, "value": "db"},
            {"name": "password", "secret": true},
            {"name": "site", "secret": false, "value": "https://shop.example.com"},
            {"name": "token", "secret": false, "value": "t"},
            {"name": "uri", "secret": true},
        ]});
        let template = template_with(json!({"outputs": {
            "uri": {"label": "Connection string", "order": 1, "masked": true, "copy": true},
            "password": {"order": 2, "masked": false, "copy": true},
            "host": {"label": "Host", "order": 2},
            "site": {"link": true},
            "token": {"masked": true},
        }}));
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: Some(&template),
            instances: vec![object("a", "shop", 1, status)],
        };
        let outputs = listed(vec![kind], &World::default()).remove(0).outputs;
        let shown: Vec<_> = outputs
            .iter()
            .map(|o| {
                (
                    o.name.as_str(),
                    o.label.as_deref(),
                    o.masked,
                    o.copy,
                    o.link,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("uri", Some("Connection string"), true, true, false),
                // One order: by key. A secret stays masked.
                ("host", Some("Host"), false, false, false),
                ("password", None, true, true, false),
                // No order: by key. No hint: masked.
                ("a", None, true, false, false),
                ("site", None, false, false, true),
                ("token", None, true, false, false),
            ]
        );
    }

    #[test]
    fn an_instance_has_the_values_of_its_template_s_columns_as_kubectl_prints_them() {
        let template = template_with(json!({"columns": [
            {"name": "Size", "value": "${params.size}"},
            {"name": "Servers", "value": "${params.servers}"},
            {"name": "TLS", "value": "${params.tls.enabled}"},
            {"name": "Class", "value": "${params.storageClass}"},
        ]}));
        let mut o = object("a", "shop", 1, json!({}));
        Arc::make_mut(&mut o).data["spec"] =
            json!({"size": "large", "servers": 3, "tls": {"enabled": true}});
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: Some(&template),
            instances: vec![o],
        };
        let columns = listed(vec![kind], &World::default()).remove(0).columns;
        assert_eq!(
            serde_json::to_value(&columns).expect("json"),
            json!([
                {"name": "Size", "value": "large"},
                {"name": "Servers", "value": "3"},
                {"name": "TLS", "value": "true"},
                {"name": "Class", "value": null},
            ])
        );
        // An instance of a kind whose template is gone has no columns.
        let orphan = Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("b", "shop", 1, json!({}))],
        };
        assert!(
            listed(vec![orphan], &World::default())[0]
                .columns
                .is_empty()
        );
    }

    #[test]
    fn a_kind_is_shown_to_whoever_may_list_it_in_the_namespace() {
        assert_eq!(
            question("stores.templates.example.com", "shop").permission(),
            "list stores.templates.example.com in shop"
        );
        assert_eq!(namespaces_question().permission(), "list namespaces");
    }

    fn ready_condition(status: &str) -> Value {
        json!([{"type": "Ready", "status": status, "reason": "r", "message": "", "lastTransitionTime": "2026-12-06T10:00:01Z"}])
    }

    fn one(world: &World, status: Value) -> Instance {
        let kind = Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("a", "shop", 1, status)],
        };
        listed(vec![kind], world).remove(0)
    }

    #[test]
    fn an_instance_lists_what_fills_its_slots_with_their_readiness_now() {
        let db = |name: &str, namespace: &str, ready: &str| {
            let mut o = object(
                name,
                namespace,
                1,
                json!({"conditions": ready_condition(ready)}),
            );
            Arc::make_mut(&mut o).types = Some(kube::api::TypeMeta {
                api_version: "templates.example.com/v1".into(),
                kind: "Postgres".into(),
            });
            ("postgres.templates.example.com".to_owned(), o)
        };
        let world = World {
            // Another group's kind of the same name, first in order, has
            // no such instances.
            crds: BTreeMap::from([(
                "Postgres".to_owned(),
                vec![
                    "postgres.a.example.com".to_owned(),
                    "postgres.templates.example.com".to_owned(),
                ],
            )]),
            instances: vec![db("orders", "shop", "False"), db("shared", "data", "True")],
            ..World::default()
        };
        let status = json!({
            "observedGeneration": 1,
            "conditions": conditions(("False", "WaitingForValue"), "False"),
            "dependencies": [
                {"slot": "db", "kind": "Postgres", "name": "orders", "ready": true},
                {"slot": "billing", "kind": "Postgres", "name": "shared", "namespace": "data",
                 "claim": "shop-a-billing", "bindingSecret": "a-billing", "ready": true},
                {"slot": "cache", "kind": "Cache", "name": "sessions", "ready": false},
            ],
        });
        let a = one(&world, status);
        assert_eq!(
            serde_json::to_value(&a.dependencies).expect("json"),
            json!([
                {"slot": "db", "kind": "Postgres", "name": "orders",
                 "crd": "postgres.templates.example.com", "ready": false, "readable": false},
                {"slot": "billing", "kind": "Postgres", "name": "shared", "namespace": "data",
                 "crd": "postgres.templates.example.com", "ready": true, "readable": false},
                {"slot": "cache", "kind": "Cache", "name": "sessions", "ready": false, "readable": false},
            ])
        );
        assert!(a.workloads.is_empty(), "no workloads");
    }

    #[test]
    fn a_shared_instance_lists_the_grants_that_name_it_and_its_claims() {
        let labels = |team: &str| BTreeMap::from([("team".to_owned(), team.to_owned())]);
        let namespaces = BTreeMap::from([
            ("shop".to_owned(), labels("shop")),
            ("shop-preview".to_owned(), labels("shop")),
            ("billing".to_owned(), labels("billing")),
        ]);
        let grant = |name: &str, resource: &str, to: Value| {
            from::<ResourceGrant>(json!({
                "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceGrant",
                "metadata": {"name": name, "namespace": "shop"},
                "spec": {"resource": {"kind": "Store", "name": resource}, "to": to},
            }))
        };
        let grants = vec![
            grant(
                "a-to-teams",
                "a",
                json!([
                    {"namespace": "billing"},
                    {"namespaceSelector": {"matchLabels": {"team": "shop"}}},
                ]),
            ),
            grant("other", "b", json!([{"namespace": "billing"}])),
        ];
        let claim = |name: &str, consumer: &str, ready: &str, message: &str| {
            from::<ResourceClaim>(json!({
                "apiVersion": "appbahn.cloud/v1alpha1", "kind": "ResourceClaim",
                "metadata": {"name": name, "namespace": "shop"},
                "spec": {
                    "resource": {"kind": "Store", "name": "a"},
                    "consumer": {"namespace": "billing", "kind": "WebApp", "name": consumer,
                                 "slot": "db", "bindingSecret": "x"},
                },
                "status": {"conditions": [{"type": "Ready", "status": ready, "reason": "r",
                    "message": message, "lastTransitionTime": "2026-12-06T10:00:01Z"}]},
            }))
        };
        let claims = vec![
            claim("billing-api-db", "api", "True", ""),
            claim(
                "billing-ledger-db",
                "ledger",
                "False",
                "the role is not there yet",
            ),
        ];
        let world = World {
            namespaces,
            grants,
            claims,
            ..World::default()
        };
        let a = one(&world, json!({"observedGeneration": 1}));
        assert_eq!(
            serde_json::to_value(&a.grants).expect("json"),
            json!([{"name": "a-to-teams", "to": ["billing", "team=shop"],
                    "namespaces": ["billing", "shop-preview"]}])
        );
        assert_eq!(
            serde_json::to_value(&a.claims).expect("json"),
            json!([
                {"name": "billing-api-db", "namespace": "billing", "kind": "WebApp",
                 "consumer": "api", "slot": "db", "ready": true},
                {"name": "billing-ledger-db", "namespace": "billing", "kind": "WebApp",
                 "consumer": "ledger", "slot": "db", "ready": false,
                 "message": "the role is not there yet"},
            ])
        );
        assert_eq!(
            sharing_question("resourceclaims", "shop").permission(),
            "list resourceclaims.appbahn.cloud in shop"
        );
    }

    #[test]
    fn an_instance_lists_the_workloads_it_rendered_as_far_as_the_person_may_list_them() {
        let workload = |kind: &'static str, value: Value| -> (&'static str, Arc<DynamicObject>) {
            (kind, from::<DynamicObject>(value))
        };
        let deployment = workload(
            "Deployment",
            json!({
                "apiVersion": "apps/v1", "kind": "Deployment",
                "metadata": {"name": "a", "namespace": "shop"},
                "spec": {"replicas": 1, "template": {"spec": {"containers": [
                    {"name": "app", "image": "ghcr.io/acme/a@sha256:1"}]}}},
                "status": {"replicas": 1, "updatedReplicas": 1, "readyReplicas": 1},
            }),
        );
        let ingress = workload(
            "Ingress",
            json!({
                "apiVersion": "networking.k8s.io/v1", "kind": "Ingress",
                "metadata": {"name": "a", "namespace": "shop",
                             "annotations": {"cert-manager.io/cluster-issuer": "apps"}},
                "spec": {"rules": [{"host": "a.shop.apps.localhost"}],
                         "tls": [{"hosts": ["a.shop.apps.localhost"]}]},
            }),
        );
        let certificate = from::<DynamicObject>(json!({
            "apiVersion": "cert-manager.io/v1", "kind": "Certificate",
            "metadata": {"name": "a-tls", "namespace": "shop", "ownerReferences": [
                {"apiVersion": "networking.k8s.io/v1", "kind": "Ingress", "name": "a", "uid": "u"}]},
            "spec": {"dnsNames": ["a.shop.apps.localhost"]},
            "status": {"conditions": [{"type": "Ready", "status": "True", "reason": "Ready", "message": "issued"}]},
        }));
        let world = World {
            workloads: vec![deployment, ingress],
            certificates: Some(vec![certificate]),
            ..World::default()
        };
        let status = json!({
            "observedGeneration": 1,
            "objects": [
                {"apiVersion": "v1", "kind": "ConfigMap", "name": "a", "manifest": "config"},
                {"apiVersion": "apps/v1", "kind": "Deployment", "name": "a", "manifest": "app"},
                {"apiVersion": "networking.k8s.io/v1", "kind": "Ingress", "name": "a", "manifest": "ingress"},
                {"apiVersion": "v1", "kind": "Service", "name": "a", "manifest": "service"},
            ],
        });
        let kind = || Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("a", "shop", 1, status.clone())],
        };
        assert_eq!(
            workload_questions("shop", &[kind()], &Tree::new(world.nodes("shop")), true)
                .iter()
                .map(Question::permission)
                .collect::<Vec<_>>(),
            [
                "list deployments.apps in shop",
                "list ingresses.networking.k8s.io in shop",
                "list services in shop",
                "list certificates.cert-manager.io in shop",
            ]
        );
        let a = listed(vec![kind()], &world).remove(0);
        assert_eq!(
            serde_json::to_value(&a.workloads).expect("json"),
            json!([
                {"kind": "Deployment", "name": "a", "health": "healthy", "facts": [
                    {"label": "Image", "value": "ghcr.io/acme/a@sha256:1"},
                    {"label": "Replicas", "value": "1 of 1 ready"},
                ]},
                {"kind": "Ingress", "name": "a", "health": null, "facts": [
                    {"label": "URL", "value": "https://a.shop.apps.localhost",
                     "href": "https://a.shop.apps.localhost",
                     "state": {"health": "healthy", "text": "Certificate issued", "message": "issued"}},
                ]},
                // Rendered, and not in the cluster yet.
                {"kind": "Service", "name": "a", "health": "missing", "facts": []},
            ])
        );
        assert!(a.workloads_denied.is_empty());

        // A person who may not list Deployments or Certificates sees
        // neither, and the permissions they lack.
        let no = [
            "list deployments.apps in shop",
            "list certificates.cert-manager.io in shop",
        ];
        let tree = Tree::new(world.nodes("shop"));
        let answers = answer(&[kind()], &tree, &world, &no);
        let a = list("shop", [kind()], &world, &tree, &answers).remove(0);
        let kinds: Vec<&str> = a.workloads.iter().map(|w| w.kind.as_str()).collect();
        assert_eq!(kinds, ["Ingress", "Service"]);
        assert!(a.workloads[0].facts[0].state.is_none());
        assert_eq!(
            a.workloads_denied,
            [
                "list certificates.cert-manager.io in shop",
                "list deployments.apps in shop"
            ]
        );

        // Without cert-manager, nobody is asked about Certificates.
        let without = World {
            certificates: None,
            ..world
        };
        assert!(
            !workload_questions("shop", &[kind()], &tree, false)
                .iter()
                .any(|q| q.resource == "certificates")
        );
        let answers = answer(&[kind()], &tree, &without, &no);
        let a = list("shop", [kind()], &without, &tree, &answers).remove(0);
        assert_eq!(a.workloads_denied, ["list deployments.apps in shop"]);
    }

    #[test]
    fn an_instance_lists_what_an_operator_made_for_it_as_far_as_the_person_may_list_it() {
        let owned = |kind: &'static str,
                     name: &str,
                     rest: Value|
         -> (&'static str, Arc<DynamicObject>) {
            let mut value = json!({
                "apiVersion": "v1", "kind": kind,
                "metadata": {"name": name, "namespace": "shop", "uid": name, "ownerReferences": [
                    {"apiVersion": "postgresql.example.com/v1", "kind": "Cluster", "name": "db", "uid": "c"}]},
            });
            if let (Some(value), Some(rest)) = (value.as_object_mut(), rest.as_object()) {
                value.extend(rest.clone());
            }
            (kind, from::<DynamicObject>(value))
        };
        let world = World {
            workloads: vec![
                owned(
                    "Service",
                    "db-rw",
                    json!({"spec": {"ports": [{"port": 5432}]}}),
                ),
                owned(
                    "PersistentVolumeClaim",
                    "db-data",
                    json!({
                        "spec": {"accessModes": ["ReadWriteOnce"], "storageClassName": "local-path",
                                 "resources": {"requests": {"storage": "1Gi"}}, "volumeName": "pv-1"},
                        "status": {"phase": "Bound", "capacity": {"storage": "1Gi"}},
                    }),
                ),
                owned(
                    "PersistentVolumeClaim",
                    "db-wal",
                    json!({
                        "spec": {"accessModes": ["ReadWriteOnce"], "volumeName": "pv-2"},
                        "status": {"phase": "Bound"},
                    }),
                ),
                owned(
                    "Pod",
                    "db-1",
                    json!({
                        "spec": {"containers": [{"name": "postgres", "image": "postgres:18"}]},
                        "status": {"phase": "Running", "conditions": [{"type": "Ready", "status": "True"}],
                                   "containerStatuses": [{"restartCount": 0}]},
                    }),
                ),
            ],
            reclaim: BTreeMap::from([
                ("pv-1".to_owned(), "Retain".to_owned()),
                ("pv-2".to_owned(), "Delete".to_owned()),
            ]),
            ..World::default()
        };
        let status = json!({
            "observedGeneration": 1,
            "objects": [{"apiVersion": "postgresql.example.com/v1", "kind": "Cluster", "name": "db", "manifest": "db"}],
        });
        let kind = || Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("a", "shop", 1, status.clone())],
        };
        assert_eq!(
            workload_questions("shop", &[kind()], &Tree::new(world.nodes("shop")), true)
                .iter()
                .map(Question::permission)
                .collect::<Vec<_>>(),
            [
                "list services in shop",
                "list persistentvolumeclaims in shop",
                "list pods in shop"
            ]
        );
        let a = listed(vec![kind()], &world).remove(0);
        assert_eq!(
            serde_json::to_value(&a.workloads).expect("json"),
            json!([
                {"kind": "Service", "name": "db-rw", "via": {"kind": "Cluster", "name": "db"},
                 "health": "healthy", "facts": [
                    {"label": "Type", "value": "ClusterIP"},
                    {"label": "Ports", "value": "5432/TCP"},
                ]},
                {"kind": "Pods", "name": "db", "via": {"kind": "Cluster", "name": "db"},
                 "health": "healthy", "facts": [
                    {"label": "Image", "value": "postgres:18"},
                    {"label": "Pods", "value": "1 of 1 ready"},
                    {"label": "Restarts", "value": "0"},
                ]},
            ])
        );
        // The Cluster's claims are among the volumes, not the workloads,
        // each kept or not when its namespace goes, by its volume's policy.
        assert_eq!(
            serde_json::to_value(&a.volumes).expect("json"),
            json!([
                {"claim": "db-data", "via": {"kind": "Cluster", "name": "db"},
                 "requested": "1Gi", "capacity": "1Gi", "storageClass": "local-path",
                 "accessModes": ["ReadWriteOnce"], "phase": "Bound", "health": "healthy",
                 "volume": "pv-1", "retained": true},
                {"claim": "db-wal", "via": {"kind": "Cluster", "name": "db"},
                 "accessModes": ["ReadWriteOnce"], "phase": "Bound", "health": "healthy",
                 "volume": "pv-2", "retained": false},
            ])
        );
        assert!(a.volumes_denied.is_none());
        let tree = Tree::new(world.nodes("shop"));
        let answers = answer(
            &[kind()],
            &tree,
            &world,
            &["list pods in shop", "list persistentvolumeclaims in shop"],
        );
        let a = list("shop", [kind()], &world, &tree, &answers).remove(0);
        assert_eq!(a.workloads.len(), 1);
        assert_eq!(a.workloads_denied, ["list pods in shop"]);
        assert!(a.volumes.is_empty());
        assert_eq!(
            a.volumes_denied.as_deref(),
            Some("list persistentvolumeclaims in shop")
        );
    }

    #[test]
    fn a_pod_s_reason_shows_only_to_whoever_answered_yes_to_listing_pods() {
        let owned = |kind: &'static str, name: &str, owner: Value, rest: Value| {
            let mut value = json!({
                "apiVersion": "v1", "kind": kind,
                "metadata": {"name": name, "namespace": "shop", "uid": name,
                             "ownerReferences": [owner]},
            });
            if let (Some(value), Some(rest)) = (value.as_object_mut(), rest.as_object()) {
                value.extend(rest.clone());
            }
            (kind, from::<DynamicObject>(value))
        };
        let deployment = from::<DynamicObject>(json!({
            "apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": "web", "namespace": "shop", "uid": "web"},
            "spec": {"replicas": 1, "template": {"spec": {"containers": [
                {"name": "app", "image": "registry.invalid/web:1"}]}}},
            "status": {"replicas": 1, "updatedReplicas": 1},
        }));
        let set = owned(
            "ReplicaSet",
            "web-7f",
            json!({"apiVersion": "apps/v1", "kind": "Deployment", "name": "web", "uid": "web"}),
            json!({}),
        );
        let pod = owned(
            "Pod",
            "web-7f-x2x4q",
            json!({"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "web-7f", "uid": "web-7f"}),
            json!({
                "spec": {"containers": [{"name": "app", "image": "registry.invalid/web:1"}]},
                "status": {"phase": "Pending", "containerStatuses": [{
                    "name": "app", "restartCount": 0,
                    "state": {"waiting": {"reason": "ImagePullBackOff",
                                          "message": "Back-off pulling image"}},
                }]},
            }),
        );
        let status = json!({
            "observedGeneration": 1,
            "conditions": [
                {"type": "Rendered", "status": "True", "reason": "Rendered", "message": "applied 1 object"},
                {"type": "Ready", "status": "False", "reason": "NotReady", "message": ""},
            ],
            "objects": [{"apiVersion": "apps/v1", "kind": "Deployment", "name": "web", "manifest": "app"}],
        });
        let kind = || Kind {
            crd: "stores.templates.example.com",
            template: None,
            instances: vec![object("a", "shop", 1, status.clone())],
        };
        // The questions are asked while the Deployment has no pods yet;
        // its first pod arrives while they are answered.
        let before = World {
            workloads: vec![("Deployment", deployment.clone()), set.clone()],
            ..World::default()
        };
        let after = World {
            workloads: vec![("Deployment", deployment), set, pod],
            ..World::default()
        };
        let asked = Tree::new(before.nodes("shop"));
        let answers = answer(&[kind()], &asked, &before, &[]);
        assert!(!answers.contains_key("list pods in shop"));

        // Built from the objects the questions saw, or from the newer ones,
        // the list shows nothing of the pod the person was not asked about.
        let now = Tree::new(after.nodes("shop"));
        for tree in [&asked, &now] {
            let a = list("shop", [kind()], &after, tree, &answers).remove(0);
            let why = a.why.expect("a reason");
            assert!(!why.failed, "{why:?}");
            assert_ne!(why.short, "image cannot be pulled");
            assert!(!why.detail.contains("web-7f-x2x4q"), "{why:?}");
            assert!(!why.detail.contains("Back-off"), "{why:?}");
        }

        // Nor to a person who answered no.
        let answers = answer(&[kind()], &now, &after, &["list pods in shop"]);
        let a = list("shop", [kind()], &after, &now, &answers).remove(0);
        assert_ne!(a.why.expect("a reason").short, "image cannot be pulled");

        // A person who may list pods, asked about the pod, sees why.
        let a = listed(vec![kind()], &after).remove(0);
        let why = a.why.expect("a reason");
        assert_eq!(why.short, "image cannot be pulled");
        assert!(why.failed);
        assert!(why.detail.contains("web-7f-x2x4q"), "{why:?}");
    }
}
