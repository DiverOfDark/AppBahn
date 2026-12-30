//! The template reconciler: check a template and the contracts it provides,
//! settle which template owns a kind, apply the generated CRD and its roles,
//! start reconciling the kind's instances, and report `Accepted` and whether
//! the CRDs the template requires are installed, `RequirementsMet`. A change
//! to a `Contract` checks the templates that provide it, have a slot of it
//! or give it to their tenants again; a change to
//! the kinds the cluster's CRDs serve checks the templates that require
//! them again.
//!
//! A template has no finalizer: deleting it completes at once, and leaves
//! its CRD, its roles and its instances in place. Its kind's reconciler
//! stops, and an instance deleted meanwhile is let go even when it was in
//! use; applying the template again picks the rest up.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use appbahn_api::{
    ACCEPTED, Contract, ContractRef, FIELD_MANAGER, REQUIREMENTS_MET, ResourceTemplate,
    TEMPLATE_LABEL,
};
use futures::{Stream, StreamExt};
use k8s_openapi::api::rbac::v1::ClusterRole;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{Condition, Time};
use k8s_openapi::jiff::Timestamp;
use kube::api::{Patch, PatchParams};
use kube::runtime::controller::{Action, Error as RunError};
use kube::runtime::reflector::{self, ObjectRef, Store};
use kube::runtime::{Controller, WatchStreamExt, watcher};
use kube::{Api, Client, Error, ResourceExt};
use serde_json::json;
use tokio::sync::mpsc;

use crate::compat;
use crate::conflict::{Claim, winner};
use crate::crd;
use crate::instances::Kinds;
use crate::rbac;
use crate::requirements::{self, Installed};
use crate::watching::Failures;
use appbahn_template::{Rejection, check, check_contracts};

/// The reasons the reconciler gives, besides those of the check.
pub mod reason {
    /// The CRD was generated and is in place.
    pub const ACCEPTED: &str = "Accepted";
    /// Another template, or a CRD AppBahn does not manage, holds the kind.
    pub const CONFLICT: &str = "Conflict";
    /// The template changes its kind in a way existing instances may not
    /// survive.
    pub const BREAKING_CHANGE: &str = "BreakingChange";
    /// The API server refused the generated CRD or its roles.
    pub const CRD_REJECTED: &str = "CRDRejected";
}

struct Context {
    client: Client,
    templates: Store<ResourceTemplate>,
    contracts: Store<Contract>,
    installed: Installed,
    kinds: Kinds,
}

/// Follows the `Contract`s into a store, until the process ends, and returns
/// the store once it holds them all, with the names of the contracts that
/// change, each sent only once the store holds the change: a template
/// checked on such a name reads the contract it was woken for.
pub(crate) async fn contracts(
    client: &Client,
) -> (Store<Contract>, impl Stream<Item = String> + Send + 'static) {
    let (store, writer) = reflector::store();
    let (changed_tx, changed_rx) = mpsc::unbounded_channel();
    let stream = reflector::reflector(
        writer,
        watcher(
            Api::<Contract>::all(client.clone()),
            watcher::Config::default(),
        ),
    )
    .default_backoff()
    .touched_objects();
    tokio::spawn(async move {
        let mut stream = std::pin::pin!(stream);
        let mut failures = Failures::new("watching contracts");
        while let Some(event) = stream.next().await {
            match event {
                // Nobody may be listening yet, or any more.
                Ok(contract) => {
                    failures.worked();
                    let _ = changed_tx.send(contract.name_any());
                }
                Err(error) => failures.failed(&error),
            }
        }
    });
    if tokio::time::timeout(Duration::from_secs(60), store.wait_until_ready())
        .await
        .is_err()
    {
        tracing::warn!("the contracts are not listed after 60 seconds");
    }
    let changed = futures::stream::unfold(changed_rx, |mut rx| async move {
        rx.recv().await.map(|name| (name, rx))
    });
    (store, changed)
}

/// Whether `template` provides the contract whose object is named `name`,
/// has a slot or a reference parameter of it or gives it to its tenants.
fn uses_contract(template: &ResourceTemplate, name: &str) -> bool {
    let referenced = template
        .spec
        .parameters
        .as_ref()
        .map(appbahn_template::refs::contracts)
        .unwrap_or_default();
    template
        .spec
        .provides
        .iter()
        .chain(
            template
                .spec
                .requires
                .values()
                .filter_map(|s| s.contract.as_ref()),
        )
        .chain(template.spec.tenancy.iter().map(|t| &t.contract))
        .chain(&referenced)
        .any(|p| ContractRef::parse(p).is_ok_and(|c| c.object_name() == name))
}

/// Runs the template controller until the process is told to stop.
pub async fn run(client: Client) {
    let templates = Api::<ResourceTemplate>::all(client.clone());
    let crds = Api::<CustomResourceDefinition>::all(client.clone());
    let controller = Controller::new(templates, watcher::Config::default());
    let store = controller.store();
    let lookup = store.clone();
    let providers = store.clone();
    let requiring = store.clone();
    let (contracts, changed_contracts) = contracts(&client).await;
    let (installed, served) = Installed::follow(&client).await;
    tokio::spawn(crate::instances::release_orphans(
        client.clone(),
        store.clone(),
    ));
    tokio::spawn(crate::observed::run(
        client.clone(),
        installed.clone(),
        appbahn_api::OBSERVED_ROLE,
        crate::observed::wanted,
    ));
    tokio::spawn(crate::observed::run(
        client.clone(),
        installed.clone(),
        appbahn_api::RENDERED_ROLE,
        crate::observed::rendered,
    ));
    let context = Arc::new(Context {
        kinds: Kinds::new(
            client.clone(),
            store.clone(),
            contracts.clone(),
            installed.clone(),
        ),
        client: client.clone(),
        templates: store,
        contracts,
        installed,
    });
    // A kind a CRD starts or stops serving meets or breaks the requirements
    // of the templates that require it, and of no other. A template's own
    // generated CRD wakes it through the watch below.
    let served = served.flat_map(move |changed| {
        let concerned: Vec<_> = requiring
            .state()
            .into_iter()
            .filter(|t| Installed::concerns(&t.spec.required_crds, &changed))
            .map(|t| ObjectRef::from_obj(&*t))
            .collect();
        futures::stream::iter(concerned)
    });
    // A new, changed or deleted contract checks the templates that provide
    // it, have a slot of it or give it to their tenants. The names come
    // from the contracts' own store, after it holds the change, so the
    // check never reads the contract as it was before.
    let contracted = changed_contracts.flat_map(move |name| {
        let concerned: Vec<_> = providers
            .state()
            .into_iter()
            .filter(|t| uses_contract(t, &name))
            .map(|t| ObjectRef::from_obj(&*t))
            .collect();
        futures::stream::iter(concerned)
    });
    let results = controller
        .reconcile_on(served)
        .reconcile_on(contracted)
        // An edit to a generated CRD, its labels included, wakes the
        // template that claims it, which applies it again.
        .watches(crds, watcher::Config::default(), move |crd| {
            let name = crd.name_any();
            let labelled = crd.labels().get(TEMPLATE_LABEL).cloned();
            lookup
                .state()
                .into_iter()
                .filter(move |t| {
                    t.spec.crd.crd_name() == name || labelled.as_deref() == Some(&t.name_any())
                })
                .map(|t| ObjectRef::from_obj(&*t))
                .collect::<Vec<_>>()
        })
        .shutdown_on_signal()
        .run(reconcile, error_policy, context);
    let mut results = std::pin::pin!(results);
    // As for instances: the queue merges several watches, so only a pause
    // in the failures ends one.
    let mut failures = Failures::new("watching templates and what they generate");
    while let Some(result) = results.next().await {
        match result {
            Ok((template, _)) => tracing::debug!(template = %template.name, "reconciled"),
            // A template deleted while queued: nothing to do.
            Err(RunError::ObjectNotFound(template)) => {
                tracing::debug!(%template, "deleted before its reconcile");
            }
            // The error policy logged it.
            Err(RunError::ReconcilerFailed(..)) => {}
            Err(RunError::QueueError(error)) => failures.failed(&error),
            Err(error) => tracing::warn!(%error, "reconcile failed"),
        }
    }
}

fn error_policy(_: Arc<ResourceTemplate>, error: &Error, _: Arc<Context>) -> Action {
    crate::log_retry(error, "a template's reconcile failed; retrying");
    Action::requeue(crate::retry())
}

async fn reconcile(template: Arc<ResourceTemplate>, ctx: Arc<Context>) -> Result<Action, Error> {
    let name = template.name_any();
    let crds = Api::<CustomResourceDefinition>::all(ctx.client.clone());
    let contracts: BTreeMap<String, Arc<Contract>> = ctx
        .contracts
        .state()
        .into_iter()
        .map(|c| (c.name_any(), c))
        .collect();
    let checked = check(&template.spec).and_then(|checked| {
        check_contracts(&template.spec, |name| contracts.get(name).map(|c| &c.spec))
            .map(|()| checked)
    });
    let outcome = match checked {
        Err(rejection) => Err(rejection),
        Ok(checked) => {
            let existing = crds.get_opt(&template.spec.crd.crd_name()).await?;
            match conflict(&template, existing.as_ref(), &ctx).await? {
                Some(rejection) => Err(rejection),
                None => match compatible(&template, existing.as_ref(), &checked.parameters) {
                    Some(rejection) => Err(rejection),
                    None => {
                        generate(
                            &name,
                            &template,
                            &checked.parameters,
                            existing.as_ref(),
                            &ctx.client,
                        )
                        .await?
                    }
                },
            }
        }
    };
    let requeue = match &outcome {
        Ok(()) => Duration::from_secs(300),
        Err(r) if r.reason == reason::CONFLICT => Duration::from_secs(10),
        Err(_) => Duration::from_secs(60),
    };
    if let Err(rejection) = &outcome {
        tracing::info!(template = %name, %rejection, "not accepted");
    }
    let generated = outcome.is_ok();
    let required = &template.spec.required_crds;
    let met = requirements::condition(required, &ctx.installed.missing(required));
    report(&template, &ctx.client, outcome, met).await?;
    if generated {
        ctx.kinds.ensure(&template);
    }
    Ok(Action::requeue(requeue))
}

/// Whether another template, or a CRD AppBahn does not manage, holds the
/// kind this template claims. A template that owns its CRD keeps its claim
/// while it is invalid, so a rival cannot take the CRD from it.
async fn conflict(
    template: &ResourceTemplate,
    existing: Option<&CustomResourceDefinition>,
    ctx: &Context,
) -> Result<Option<Rejection>, Error> {
    let crds = Api::<CustomResourceDefinition>::all(ctx.client.clone());
    let own = &template.spec.crd;
    if let Some(existing) = existing
        && !crd::is_generated(existing)
    {
        return Ok(Some(Rejection::new(
            reason::CONFLICT,
            format!(
                "the CRD {} already exists and is not managed by AppBahn",
                own.crd_name()
            ),
        )));
    }
    let claimants: Vec<_> = ctx
        .templates
        .state()
        .into_iter()
        .filter(|t| t.name_any() != template.name_any())
        .filter(|t| {
            let other = &t.spec.crd;
            other.group == own.group && (other.kind == own.kind || other.plural == own.plural)
        })
        .collect();
    let mut rivals = Vec::new();
    for t in claimants {
        let owns = owns_crd(&crds, &t).await?;
        if owns || check(&t.spec).is_ok() {
            rivals.push((t, owns));
        }
    }
    if rivals.is_empty() {
        return Ok(None);
    }
    let mut claims: Vec<Claim> = rivals.iter().map(|(t, owns)| claim(t, *owns)).collect();
    claims.push(claim(template, owns_crd(&crds, template).await?));
    let first = winner(&claims);
    Ok((first != template.name_any()).then(|| {
        Rejection::new(
            reason::CONFLICT,
            format!(
                "the template {first:?} already generates the kind {} in {}",
                own.kind, own.group
            ),
        )
    }))
}

/// Whether the template's CRD exists and is labelled as its own.
async fn owns_crd(
    crds: &Api<CustomResourceDefinition>,
    template: &ResourceTemplate,
) -> Result<bool, Error> {
    Ok(crds
        .get_opt(&template.spec.crd.crd_name())
        .await?
        .is_some_and(|c| c.labels().get(TEMPLATE_LABEL) == Some(&template.name_any())))
}

fn claim(template: &ResourceTemplate, owns_crd: bool) -> Claim {
    Claim {
        name: template.name_any(),
        created: template.metadata.creation_timestamp.as_ref().map(|c| c.0),
        owns_crd,
    }
}

/// Whether the template's new version only adds to the kind its CRD was last
/// generated with; a breaking change needs a new kind.
fn compatible(
    template: &ResourceTemplate,
    existing: Option<&CustomResourceDefinition>,
    parameters: &serde_json::Value,
) -> Option<Rejection> {
    let previous = crd::generated_from(existing?)?;
    let own = &template.spec.crd;
    let breaking = |message: String| {
        Some(Rejection::new(
            reason::BREAKING_CHANGE,
            format!(
                "{message}; a generated kind only grows, so a breaking change needs a new kind"
            ),
        ))
    };
    for (field, value) in [("kind", &own.kind), ("version", &own.version)] {
        if previous[field].as_str().is_some_and(|p| p != value) {
            return breaking(format!(
                "crd.{field} changes from {} to {value:?}",
                previous[field]
            ));
        }
    }
    compat::breaking(&previous["parameters"], parameters, "parameters").and_then(breaking)
}

/// Applies the CRD and roles of a checked template, at once, and the CRD
/// only when `existing`, the live one, is not as generated. An API server
/// refusal is the template's fault and becomes its rejection; anything else
/// is retried.
async fn generate(
    name: &str,
    template: &ResourceTemplate,
    parameters: &serde_json::Value,
    existing: Option<&CustomResourceDefinition>,
    client: &Client,
) -> Result<Result<(), Rejection>, Error> {
    let params = PatchParams::apply(FIELD_MANAGER).force();
    let roles = Api::<ClusterRole>::all(client.clone());
    let applied =
        futures::future::join_all(rbac::for_kind(name, &template.spec.crd).into_iter().map(
            |role| {
                let (roles, params) = (&roles, &params);
                async move {
                    roles
                        .patch(&role.name_any(), params, &Patch::Apply(&role))
                        .await
                }
            },
        ));
    let (crd, applied) = futures::join!(
        generate_crd(name, template, parameters, existing, client),
        applied
    );
    if let Err(rejection) = crd? {
        return Ok(Err(rejection));
    }
    for role in applied {
        if let Err(e) = role {
            return refused(e);
        }
    }
    Ok(Ok(()))
}

/// The rejection for an API server's refusal of what a template generates,
/// or the error to retry.
fn refused(e: kube::Error) -> Result<Result<(), Rejection>, Error> {
    match e {
        kube::Error::Api(status) if (400..500).contains(&status.code) => Ok(Err(Rejection::new(
            reason::CRD_REJECTED,
            format!(
                "the API server refused the generated CRD: {}",
                status.message
            ),
        ))),
        other => Err(other),
    }
}

/// Applies the CRD of a checked template, unless `existing` is as
/// generated.
async fn generate_crd(
    name: &str,
    template: &ResourceTemplate,
    parameters: &serde_json::Value,
    existing: Option<&CustomResourceDefinition>,
    client: &Client,
) -> Result<Result<(), Rejection>, Error> {
    let crd = crd::generated(name, &template.spec, parameters);
    if existing.is_some_and(|live| crd::as_generated(live, &crd)) {
        return Ok(Ok(()));
    }
    let params = PatchParams::apply(FIELD_MANAGER).force();
    let crds = Api::<CustomResourceDefinition>::all(client.clone());
    let crd_name = template.spec.crd.crd_name();
    let live = match crds.patch(&crd_name, &params, &Patch::Apply(&crd)).await {
        Ok(live) => live,
        Err(e) => return refused(e),
    };
    // An apply sets the fields AppBahn owns, but leaves fields someone else
    // added; writing the whole spec back removes them too.
    if crd::drifted(&live.spec, &crd.spec) {
        tracing::info!(crd = %crd_name, "reverting an edit to the generated CRD");
        let mut replacement = crd.clone();
        replacement.metadata = live.metadata.clone();
        replacement.metadata.managed_fields = None;
        let labels = replacement.metadata.labels.get_or_insert_default();
        labels.extend(crd.metadata.labels.clone().unwrap_or_default());
        let annotations = replacement.metadata.annotations.get_or_insert_default();
        annotations.extend(crd.metadata.annotations.clone().unwrap_or_default());
        crds.replace(&crd_name, &crate::created_as_manager(), &replacement)
            .await?;
    }
    Ok(Ok(()))
}

/// Writes the `Accepted` and `RequirementsMet` conditions, unless they
/// already say the same.
async fn report(
    template: &ResourceTemplate,
    client: &Client,
    outcome: Result<(), Rejection>,
    requirements: (&'static str, &'static str, String),
) -> Result<(), Error> {
    let generation = template.metadata.generation;
    let accepted = match outcome {
        Ok(()) => (
            "True",
            reason::ACCEPTED,
            format!("generated the CRD {}", template.spec.crd.crd_name()),
        ),
        Err(r) => ("False", r.reason, r.message),
    };
    let condition = |type_: &str, (status, reason, message): (&str, &str, String)| {
        let current = template
            .status
            .as_ref()
            .and_then(|s| s.conditions.iter().find(|c| c.type_ == type_));
        let same = current.is_some_and(|c| {
            c.status == status
                && c.reason == reason
                && c.message == message
                && c.observed_generation == generation
        });
        let since = current
            .filter(|c| c.status == status)
            .map(|c| c.last_transition_time.clone())
            .unwrap_or_else(|| Time(Timestamp::now()));
        let condition = Condition {
            type_: type_.to_owned(),
            status: status.to_owned(),
            reason: reason.to_owned(),
            message,
            last_transition_time: since,
            observed_generation: generation,
        };
        (same, condition)
    };
    let (accepted_same, accepted) = condition(ACCEPTED, accepted);
    let (met_same, met) = condition(REQUIREMENTS_MET, requirements);
    if accepted_same && met_same {
        return Ok(());
    }
    let patch = json!({"status": {
        "conditions": [accepted, met],
        "observedGeneration": generation,
    }});
    Api::<ResourceTemplate>::all(client.clone())
        .patch_status(
            &template.name_any(),
            &PatchParams::default(),
            &Patch::Merge(&patch),
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contract_concerns_the_templates_that_provide_it_have_a_slot_of_it_or_give_it_to_tenants() {
        let template = |spec: serde_json::Value| -> ResourceTemplate {
            let mut full = json!({
                "crd": {"group": "templates.appbahn.cloud", "kind": "Toy", "plural": "toys", "version": "v1"},
                "templateVersion": "1.0.0",
                "parameters": {"type": "object"},
                "manifests": [],
            });
            full.as_object_mut()
                .expect("an object")
                .extend(spec.as_object().expect("an object").clone());
            serde_json::from_value(json!({
                "apiVersion": "appbahn.cloud/v1alpha1",
                "kind": "ResourceTemplate",
                "metadata": {"name": "toy"},
                "spec": full,
            }))
            .expect("a template")
        };
        let provider = template(json!({"provides": ["toy/v1"]}));
        let slotted =
            template(json!({"requires": {"cache": {"contract": "toy/v1", "optional": true}}}));
        let unrelated = template(json!({"requires": {"db": {"contract": "postgresql/v1"}}}));
        assert!(uses_contract(&provider, "toy-v1"));
        assert!(uses_contract(&slotted, "toy-v1"));
        assert!(!uses_contract(&unrelated, "toy-v1"));
        assert!(!uses_contract(&slotted, "toy-v2"));
    }
}
