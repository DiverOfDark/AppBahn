//! The project reconciler: give each environment of a `Project` its
//! namespace, labelled with the project and the environment, with an empty
//! canvas layout, and keep it so;
//! keep the namespace of an environment the project no longer has, and
//! report it as orphaned, or delete it when its deletion policy says so; and
//! report `Ready` and each environment's namespace in the project's status.
//!
//! An environment that sets `quota` or `limits` gets a ResourceQuota or a
//! LimitRange named `appbahn` in its namespace, applied server-side and so
//! put back when changed by hand; one whose field the environment no longer
//! sets is deleted. The namespace of a removed environment keeps them while
//! it is orphaned. Quotas and LimitRanges of anyone else are left alone.
//!
//! A namespace a target names is adopted when it carries no project label,
//! or this project's; one labelled for another project is left as it is,
//! and the environment is not ready. A namespace keeps its labels while it
//! is orphaned, so adding its environment back re-attaches it. Its
//! annotation records the deletion policy the controller last applied: that
//! is what removing the environment, or deleting the project, does to it.
//!
//! A project has a finalizer only while it has an environment that deletes
//! its namespace: deleting the project then asks to delete those namespaces
//! and completes at once, without waiting for them to be gone.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use appbahn_api::{
    CANVAS_LAYOUT, DELETE, ENVIRONMENT_DELETION_POLICY, ENVIRONMENT_LABEL, ENVIRONMENTS_FINALIZER,
    Environment, EnvironmentDeletionPolicy, EnvironmentStatus, FIELD_MANAGER, MANAGED_BY, MANAGER,
    OrphanedNamespace, PROJECT_LABEL, Project, ProjectSpec, QUOTA, READY,
};
use futures::StreamExt;
use k8s_openapi::api::core::v1::{
    ConfigMap, LimitRange, LimitRangeSpec, Namespace, ResourceQuota, ResourceQuotaSpec,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{Condition, ObjectMeta, Time};
use k8s_openapi::jiff::Timestamp;
use kube::api::{DeleteParams, ListParams, Patch, PatchParams};
use kube::runtime::controller::{Action, Error as RunError};
use kube::runtime::reflector::ObjectRef;
use kube::runtime::{Controller, watcher};
use kube::{Api, Client, Error, Resource, ResourceExt};
use serde_json::json;

use crate::watching::Failures;

/// The reasons of a project's `Ready` condition.
pub mod reason {
    /// Every environment's namespace exists and carries its labels.
    pub const ENVIRONMENTS_READY: &str = "EnvironmentsReady";
    /// A namespace a target names belongs to another project.
    pub const NAMESPACE_CONFLICT: &str = "NamespaceConflict";
    /// A namespace a target names is being deleted.
    pub const NAMESPACE_TERMINATING: &str = "NamespaceTerminating";
    /// The API server refused an environment's ResourceQuota or LimitRange.
    pub const QUOTA_REFUSED: &str = "QuotaRefused";
}

/// What the reconciler reads of a namespace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Live {
    /// Its project label.
    pub project: Option<String>,
    /// Its environment label.
    pub environment: Option<String>,
    /// Its deletion-policy annotation.
    pub policy: Option<String>,
    /// Whether it is being deleted.
    pub terminating: bool,
    /// The version read, so a write fails when someone changed it since.
    pub resource_version: Option<String>,
}

impl Live {
    fn of(namespace: &Namespace) -> Self {
        let labels = namespace.labels();
        Live {
            project: labels.get(PROJECT_LABEL).cloned(),
            environment: labels.get(ENVIRONMENT_LABEL).cloned(),
            policy: namespace
                .annotations()
                .get(ENVIRONMENT_DELETION_POLICY)
                .cloned(),
            terminating: namespace.metadata.deletion_timestamp.is_some(),
            resource_version: namespace.resource_version(),
        }
    }
}

/// A change to a namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Create the namespace, labelled for the environment.
    Create {
        namespace: String,
        environment: String,
        policy: EnvironmentDeletionPolicy,
    },
    /// Label an existing namespace for the environment.
    Label {
        namespace: String,
        environment: String,
        policy: EnvironmentDeletionPolicy,
        resource_version: Option<String>,
    },
    /// Delete the namespace of an environment removed with the policy
    /// `Delete`.
    Delete { namespace: String },
}

/// What a reconcile does and then reports.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The changes to namespaces, in order.
    pub steps: Vec<Step>,
    /// Each environment's namespace, as it is once the steps are done.
    pub environments: Vec<EnvironmentStatus>,
    /// The namespaces kept of environments the project no longer has.
    pub orphaned: Vec<OrphanedNamespace>,
    /// Why environments are not ready: a reason and a message each.
    pub problems: Vec<(&'static str, String)>,
    /// The namespaces in place once the steps are done, each with the
    /// environment that keeps its quota and limits.
    pub in_place: Vec<(String, Environment)>,
}

impl Plan {
    /// The project's `Ready` condition: its status, reason and message.
    pub fn ready(&self) -> (&'static str, &'static str, String) {
        match self.problems.first() {
            None => (
                "True",
                reason::ENVIRONMENTS_READY,
                match self.environments.len() {
                    0 => "the project has no environments".to_owned(),
                    1 => "the environment's namespace is in place".to_owned(),
                    n => format!("the namespaces of {n} environments are in place"),
                },
            ),
            Some((reason, _)) => (
                "False",
                reason,
                self.problems
                    .iter()
                    .map(|(_, m)| m.as_str())
                    .collect::<Vec<_>>()
                    .join("; "),
            ),
        }
    }
}

/// What to do for the project `project` with `spec`, or with none while it
/// is being deleted, given `live`: every namespace labelled with the
/// project, and each namespace a target names that exists.
pub fn plan(project: &str, spec: Option<&ProjectSpec>, live: &BTreeMap<String, Live>) -> Plan {
    let mut plan = Plan::default();
    let mut targets = BTreeSet::new();
    let environments = spec.map(|s| s.environments.as_slice()).unwrap_or_default();
    for environment in environments {
        let policy = environment.deletion_policy;
        for target in &environment.targets {
            let namespace = &target.namespace;
            targets.insert(namespace.as_str());
            let problem = match live.get(namespace) {
                None => {
                    plan.steps.push(Step::Create {
                        namespace: namespace.clone(),
                        environment: environment.name.clone(),
                        policy,
                    });
                    None
                }
                Some(found) if found.terminating => Some((
                    reason::NAMESPACE_TERMINATING,
                    format!(
                        "the namespace {namespace} of the environment {} is being deleted; it is created again once it is gone",
                        environment.name
                    ),
                )),
                Some(Live {
                    project: Some(other),
                    ..
                }) if other != project => Some((
                    reason::NAMESPACE_CONFLICT,
                    format!(
                        "the namespace {namespace} of the environment {} belongs to the project {other}",
                        environment.name
                    ),
                )),
                Some(found) => {
                    let labelled = found.project.as_deref() == Some(project)
                        && found.environment.as_deref() == Some(&environment.name)
                        && found.policy.as_deref() == Some(policy.as_str());
                    if !labelled {
                        plan.steps.push(Step::Label {
                            namespace: namespace.clone(),
                            environment: environment.name.clone(),
                            policy,
                            resource_version: found.resource_version.clone(),
                        });
                    }
                    None
                }
            };
            if problem.is_none() {
                plan.in_place.push((namespace.clone(), environment.clone()));
            }
            plan.environments.push(EnvironmentStatus {
                name: environment.name.clone(),
                namespace: namespace.clone(),
                ready: problem.is_none(),
                message: problem.as_ref().map(|(_, m)| m.clone()),
            });
            plan.problems.extend(problem);
        }
    }
    for (namespace, found) in live {
        if found.project.as_deref() != Some(project)
            || targets.contains(namespace.as_str())
            || found.terminating
        {
            continue;
        }
        if found.policy.as_deref() == Some(DELETE) {
            plan.steps.push(Step::Delete {
                namespace: namespace.clone(),
            });
        } else {
            plan.orphaned.push(OrphanedNamespace {
                namespace: namespace.clone(),
                environment: found.environment.clone().unwrap_or_default(),
            });
        }
    }
    plan
}

/// Whether the project has an environment that deletes its namespace: it
/// then needs [`ENVIRONMENTS_FINALIZER`].
pub fn needs_finalizer(spec: &ProjectSpec) -> bool {
    spec.environments
        .iter()
        .any(|e| e.deletion_policy == EnvironmentDeletionPolicy::Delete)
}

/// The ResourceQuota and the LimitRange an environment keeps in its
/// namespace, of the project `project`: none for a field it does not set.
pub fn limits_of(
    project: &str,
    environment: &Environment,
) -> (Option<ResourceQuota>, Option<LimitRange>) {
    let metadata = ObjectMeta {
        name: Some(QUOTA.to_owned()),
        labels: Some(BTreeMap::from([
            (MANAGED_BY.to_owned(), MANAGER.to_owned()),
            (PROJECT_LABEL.to_owned(), project.to_owned()),
            (ENVIRONMENT_LABEL.to_owned(), environment.name.clone()),
        ])),
        ..ObjectMeta::default()
    };
    let quota = (!environment.quota.is_empty()).then(|| ResourceQuota {
        metadata: metadata.clone(),
        spec: Some(ResourceQuotaSpec {
            hard: Some(environment.quota.clone()),
            ..ResourceQuotaSpec::default()
        }),
        ..ResourceQuota::default()
    });
    let limits = (!environment.limits.is_empty()).then(|| LimitRange {
        metadata,
        spec: Some(LimitRangeSpec {
            limits: environment.limits.clone(),
        }),
    });
    (quota, limits)
}

/// The labels and annotations of an environment's namespace.
fn marks(project: &str, environment: &str, policy: EnvironmentDeletionPolicy) -> ObjectMeta {
    ObjectMeta {
        labels: Some(BTreeMap::from([
            (PROJECT_LABEL.to_owned(), project.to_owned()),
            (ENVIRONMENT_LABEL.to_owned(), environment.to_owned()),
        ])),
        annotations: Some(BTreeMap::from([(
            ENVIRONMENT_DELETION_POLICY.to_owned(),
            policy.as_str().to_owned(),
        )])),
        ..ObjectMeta::default()
    }
}

struct Context {
    client: Client,
}

/// Runs the project controller until the process is told to stop.
pub async fn run(client: Client) {
    let projects = Api::<Project>::all(client.clone());
    let namespaces = Api::<Namespace>::all(client.clone());
    let context = Arc::new(Context {
        client: client.clone(),
    });
    // A change to a labelled namespace, its deletion included, wakes the
    // project its label names.
    let results = Controller::new(projects, watcher::Config::default())
        .watches(
            namespaces,
            watcher::Config::default().labels(PROJECT_LABEL),
            of_project,
        )
        .watches(
            Api::<ResourceQuota>::all(client.clone()),
            kept(),
            of_project,
        )
        .watches(Api::<LimitRange>::all(client.clone()), kept(), of_project)
        .shutdown_on_signal()
        .run(reconcile, error_policy, context);
    let mut results = std::pin::pin!(results);
    let mut failures = Failures::new("watching projects and their namespaces");
    while let Some(result) = results.next().await {
        match result {
            Ok((project, _)) => tracing::debug!(project = %project.name, "reconciled"),
            Err(RunError::ObjectNotFound(project)) => {
                tracing::debug!(%project, "deleted before its reconcile");
            }
            Err(RunError::ReconcilerFailed(..)) => {}
            Err(RunError::QueueError(error)) => failures.failed(&error),
            Err(error) => tracing::warn!(%error, "reconcile failed"),
        }
    }
}

/// The ResourceQuotas and LimitRanges the controller keeps: a change to one
/// wakes its project, which puts it back.
fn kept() -> watcher::Config {
    watcher::Config::default().labels(&format!("{MANAGED_BY}={MANAGER},{PROJECT_LABEL}"))
}

/// The project an object's label names.
fn of_project<K: Resource>(object: K) -> Option<ObjectRef<Project>> {
    object
        .meta()
        .labels
        .as_ref()?
        .get(PROJECT_LABEL)
        .map(|p| ObjectRef::new(p))
}

fn error_policy(_: Arc<Project>, error: &Error, _: Arc<Context>) -> Action {
    crate::log_retry(error, "a project's reconcile failed; retrying");
    Action::requeue(crate::retry())
}

async fn reconcile(project: Arc<Project>, ctx: Arc<Context>) -> Result<Action, Error> {
    let name = project.name_any();
    let namespaces = Api::<Namespace>::all(ctx.client.clone());
    let projects = Api::<Project>::all(ctx.client.clone());
    let deleting = project.metadata.deletion_timestamp.is_some();
    let labelled = ListParams::default().labels(&format!("{PROJECT_LABEL}={name}"));
    let mut live: BTreeMap<String, Live> = namespaces
        .list(&labelled)
        .await?
        .into_iter()
        .map(|n| (n.name_any(), Live::of(&n)))
        .collect();
    if !deleting {
        for target in project.spec.environments.iter().flat_map(|e| &e.targets) {
            if !live.contains_key(&target.namespace)
                && let Some(found) = namespaces.get_opt(&target.namespace).await?
            {
                live.insert(target.namespace.clone(), Live::of(&found));
            }
        }
    }
    let finalizers = project.finalizers();
    let has_finalizer = finalizers.iter().any(|f| f == ENVIRONMENTS_FINALIZER);
    let wants_finalizer = !deleting && needs_finalizer(&project.spec);
    // The finalizer goes on before any namespace is marked to be deleted
    // with the project.
    if wants_finalizer && !has_finalizer {
        let mut with = finalizers.to_vec();
        with.push(ENVIRONMENTS_FINALIZER.to_owned());
        set_finalizers(&projects, &project, with).await?;
    }
    let mut plan = plan(&name, (!deleting).then_some(&project.spec), &live);
    for step in &plan.steps {
        apply(&namespaces, &name, step).await?;
    }
    for (namespace, environment) in &plan.in_place {
        if let Some(refused) = keep_limits(&ctx.client, &name, namespace, environment).await? {
            if let Some(status) = plan
                .environments
                .iter_mut()
                .find(|e| &e.namespace == namespace)
            {
                status.ready = false;
                status.message = Some(refused.clone());
            }
            plan.problems.push((reason::QUOTA_REFUSED, refused));
        }
    }
    if has_finalizer && !wants_finalizer {
        let without = finalizers
            .iter()
            .filter(|f| *f != ENVIRONMENTS_FINALIZER)
            .cloned()
            .collect();
        set_finalizers(&projects, &project, without).await?;
    }
    if deleting {
        return Ok(Action::await_change());
    }
    report(&projects, &project, &plan).await?;
    Ok(Action::requeue(if plan.problems.is_empty() {
        Duration::from_secs(300)
    } else {
        Duration::from_secs(30)
    }))
}

/// Carries out one step on the namespaces.
async fn apply(namespaces: &Api<Namespace>, project: &str, step: &Step) -> Result<(), Error> {
    match step {
        Step::Create {
            namespace,
            environment,
            policy,
        } => {
            tracing::info!(%project, %environment, %namespace, "creating the environment's namespace");
            let created = Namespace {
                metadata: ObjectMeta {
                    name: Some(namespace.clone()),
                    ..marks(project, environment, *policy)
                },
                ..Namespace::default()
            };
            namespaces
                .create(&crate::created_as_manager(), &created)
                .await?;
            canvas_layout(namespaces, namespace).await?;
        }
        Step::Label {
            namespace,
            environment,
            policy,
            resource_version,
        } => {
            tracing::info!(%project, %environment, %namespace, "labelling the environment's namespace");
            let marks = marks(project, environment, *policy);
            let patch = json!({"metadata": {
                "labels": marks.labels,
                "annotations": marks.annotations,
                "resourceVersion": resource_version,
            }});
            let params = PatchParams {
                field_manager: Some(FIELD_MANAGER.to_owned()),
                ..PatchParams::default()
            };
            namespaces
                .patch(namespace, &params, &Patch::Merge(&patch))
                .await?;
            canvas_layout(namespaces, namespace).await?;
        }
        Step::Delete { namespace } => {
            tracing::info!(%project, %namespace, "deleting the namespace of a removed environment");
            crate::written(namespaces.delete(namespace, &DeleteParams::default()).await)?;
        }
    }
    Ok(())
}

/// Keeps the environment's ResourceQuota and LimitRange in `namespace` as it
/// sets them. Returns why the API server refused one, which the project
/// reports, rather than failing the reconcile.
async fn keep_limits(
    client: &Client,
    project: &str,
    namespace: &str,
    environment: &Environment,
) -> Result<Option<String>, Error> {
    let (quota, limits) = limits_of(project, environment);
    let quotas = Api::<ResourceQuota>::namespaced(client.clone(), namespace);
    let ranges = Api::<LimitRange>::namespaced(client.clone(), namespace);
    let what = |kind: &str| {
        format!(
            "the {kind} of the environment {} in {namespace}",
            environment.name
        )
    };
    if let Some(refused) = keep(&quotas, quota, &what("ResourceQuota")).await? {
        return Ok(Some(refused));
    }
    keep(&ranges, limits, &what("LimitRange")).await
}

/// Applies `wanted`, or deletes the object [`QUOTA`] the controller keeps
/// when nothing is wanted; one of that name it does not keep stays. Returns
/// why the API server refused `wanted`.
async fn keep<K>(api: &Api<K>, wanted: Option<K>, what: &str) -> Result<Option<String>, Error>
where
    K: Resource + Clone + std::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned,
    K::DynamicType: Default,
{
    match wanted {
        Some(object) => {
            let params = PatchParams::apply(FIELD_MANAGER).force();
            match api.patch(QUOTA, &params, &Patch::Apply(&object)).await {
                Ok(_) => Ok(None),
                Err(Error::Api(s)) if s.code == 422 || s.code == 400 => {
                    Ok(Some(format!("Kubernetes refused {what}: {}", s.message)))
                }
                Err(e) => Err(e),
            }
        }
        None => {
            let Some(found) = api.get_opt(QUOTA).await? else {
                return Ok(None);
            };
            if found.meta().labels.as_ref().and_then(|l| l.get(MANAGED_BY))
                != Some(&MANAGER.to_owned())
            {
                return Ok(None);
            }
            tracing::info!(%what, "deleting what the environment no longer sets");
            crate::written(api.delete(QUOTA, &DeleteParams::default()).await).map(|()| None)
        }
    }
}

/// Gives an environment's namespace its canvas layout, an empty ConfigMap,
/// unless it has one: people then save where they place its nodes with the
/// built-in roles, which may change that ConfigMap but create none.
async fn canvas_layout(namespaces: &Api<Namespace>, namespace: &str) -> Result<(), Error> {
    let maps = Api::<ConfigMap>::namespaced(namespaces.clone().into_client(), namespace);
    let layout = ConfigMap {
        metadata: ObjectMeta {
            name: Some(CANVAS_LAYOUT.to_owned()),
            labels: Some([(MANAGED_BY.to_owned(), MANAGER.to_owned())].into()),
            ..ObjectMeta::default()
        },
        ..ConfigMap::default()
    };
    match maps.create(&crate::created_as_manager(), &layout).await {
        Ok(_) => Ok(()),
        Err(Error::Api(s)) if s.code == 409 => Ok(()),
        Err(e) => Err(e),
    }
}

/// Sets the project's finalizers, failing when it changed since it was read.
async fn set_finalizers(
    projects: &Api<Project>,
    project: &Project,
    finalizers: Vec<String>,
) -> Result<(), Error> {
    let patch = json!({"metadata": {
        "finalizers": finalizers,
        "resourceVersion": project.resource_version(),
    }});
    projects
        .patch(
            &project.name_any(),
            &PatchParams::default(),
            &Patch::Merge(&patch),
        )
        .await?;
    Ok(())
}

/// Writes the project's status, unless it already says the same.
async fn report(projects: &Api<Project>, project: &Project, plan: &Plan) -> Result<(), Error> {
    let generation = project.metadata.generation;
    let (status, reason, message) = plan.ready();
    let current = project.status.as_ref();
    let condition = current.and_then(|s| s.conditions.iter().find(|c| c.type_ == READY));
    let since = condition
        .filter(|c| c.status == status)
        .map(|c| c.last_transition_time.clone())
        .unwrap_or_else(|| Time(Timestamp::now()));
    let ready = Condition {
        type_: READY.to_owned(),
        status: status.to_owned(),
        reason: reason.to_owned(),
        message,
        last_transition_time: since,
        observed_generation: generation,
    };
    let same = current.is_some_and(|s| {
        s.conditions == [ready.clone()]
            && s.observed_generation == generation
            && s.environments == plan.environments
            && s.orphaned == plan.orphaned
    });
    if same {
        return Ok(());
    }
    // A merge patch replaces each list whole, so empty ones are sent too.
    let patch = json!({"status": {
        "conditions": [ready],
        "observedGeneration": generation,
        "environments": plan.environments,
        "orphaned": plan.orphaned,
    }});
    projects
        .patch_status(
            &project.name_any(),
            &PatchParams::default(),
            &Patch::Merge(&patch),
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use appbahn_api::{Environment, EnvironmentTarget};

    fn environment(name: &str, namespace: &str, policy: EnvironmentDeletionPolicy) -> Environment {
        Environment {
            name: name.to_owned(),
            targets: vec![EnvironmentTarget {
                namespace: namespace.to_owned(),
            }],
            deletion_policy: policy,
            ..Environment::default()
        }
    }

    fn spec(environments: Vec<Environment>) -> ProjectSpec {
        ProjectSpec {
            owners: vec!["checkout".to_owned()],
            environments,
        }
    }

    fn labelled(project: &str, environment: &str, policy: &str) -> Live {
        Live {
            project: Some(project.to_owned()),
            environment: Some(environment.to_owned()),
            policy: Some(policy.to_owned()),
            terminating: false,
            resource_version: Some("7".to_owned()),
        }
    }

    use EnvironmentDeletionPolicy::{Delete, Orphan};

    #[test]
    fn a_project_is_ready_once_each_environment_has_its_namespace() {
        let shop = spec(vec![
            environment("dev", "shop-dev", Orphan),
            environment("prod", "shop-prod", Orphan),
        ]);
        let live = BTreeMap::from([
            ("shop-dev".to_owned(), labelled("shop", "dev", "Orphan")),
            ("shop-prod".to_owned(), labelled("shop", "prod", "Orphan")),
        ]);
        let plan = plan("shop", Some(&shop), &live);
        assert_eq!(plan.steps, []);
        assert_eq!(
            plan.ready(),
            (
                "True",
                reason::ENVIRONMENTS_READY,
                "the namespaces of 2 environments are in place".to_owned()
            )
        );
        assert_eq!(
            plan.environments,
            [
                EnvironmentStatus {
                    name: "dev".into(),
                    namespace: "shop-dev".into(),
                    ready: true,
                    message: None,
                },
                EnvironmentStatus {
                    name: "prod".into(),
                    namespace: "shop-prod".into(),
                    ready: true,
                    message: None,
                },
            ]
        );
        assert!(!needs_finalizer(&shop));
    }

    #[test]
    fn a_missing_namespace_is_created_and_a_wrongly_labelled_one_labelled_again() {
        let shop = spec(vec![
            environment("dev", "shop-dev", Orphan),
            environment("prod", "shop-prod", Orphan),
        ]);
        let live = BTreeMap::from([("shop-dev".to_owned(), labelled("shop", "staging", "Orphan"))]);
        let plan = plan("shop", Some(&shop), &live);
        assert_eq!(
            plan.steps,
            [
                Step::Label {
                    namespace: "shop-dev".into(),
                    environment: "dev".into(),
                    policy: Orphan,
                    resource_version: Some("7".into()),
                },
                Step::Create {
                    namespace: "shop-prod".into(),
                    environment: "prod".into(),
                    policy: Orphan,
                },
            ]
        );
        assert_eq!(plan.ready().0, "True");
        let meta = marks("shop", "dev", Orphan);
        assert_eq!(
            meta.labels.expect("labels"),
            BTreeMap::from([
                ("appbahn.cloud/project".to_owned(), "shop".to_owned()),
                ("appbahn.cloud/environment".to_owned(), "dev".to_owned()),
            ])
        );
        assert_eq!(
            meta.annotations.expect("annotations")[ENVIRONMENT_DELETION_POLICY],
            "Orphan"
        );
    }

    #[test]
    fn an_unlabelled_namespace_is_adopted_and_another_projects_is_left_alone() {
        let shop = spec(vec![
            environment("dev", "shop-dev", Orphan),
            environment("prod", "billing-prod", Orphan),
        ]);
        let live = BTreeMap::from([
            ("shop-dev".to_owned(), Live::default()),
            (
                "billing-prod".to_owned(),
                labelled("billing", "prod", "Orphan"),
            ),
        ]);
        let plan = plan("shop", Some(&shop), &live);
        assert_eq!(
            plan.steps,
            [Step::Label {
                namespace: "shop-dev".into(),
                environment: "dev".into(),
                policy: Orphan,
                resource_version: None,
            }]
        );
        assert_eq!(
            plan.ready(),
            (
                "False",
                reason::NAMESPACE_CONFLICT,
                "the namespace billing-prod of the environment prod belongs to the project billing"
                    .to_owned()
            )
        );
        assert!(plan.environments[0].ready);
        assert!(!plan.environments[1].ready);
        // Another project's namespace is never orphaned or deleted.
        assert_eq!(plan.orphaned, []);
    }

    #[test]
    fn a_namespace_being_deleted_is_not_ready_until_it_can_be_created_again() {
        let shop = spec(vec![environment("dev", "shop-dev", Orphan)]);
        let live = BTreeMap::from([(
            "shop-dev".to_owned(),
            Live {
                terminating: true,
                ..labelled("shop", "dev", "Orphan")
            },
        )]);
        let plan = plan("shop", Some(&shop), &live);
        assert_eq!(plan.steps, []);
        assert_eq!(plan.ready().1, reason::NAMESPACE_TERMINATING);
    }

    #[test]
    fn a_removed_environment_keeps_its_namespace_as_orphaned_until_added_back() {
        let live = BTreeMap::from([
            ("shop-dev".to_owned(), labelled("shop", "dev", "Orphan")),
            ("shop-prod".to_owned(), labelled("shop", "prod", "Orphan")),
        ]);
        let dev_only = spec(vec![environment("dev", "shop-dev", Orphan)]);
        let removed = plan("shop", Some(&dev_only), &live);
        assert_eq!(removed.steps, []);
        assert_eq!(
            removed.orphaned,
            [OrphanedNamespace {
                namespace: "shop-prod".into(),
                environment: "prod".into(),
            }]
        );
        assert_eq!(removed.ready().0, "True");
        let both = spec(vec![
            environment("dev", "shop-dev", Orphan),
            environment("prod", "shop-prod", Orphan),
        ]);
        let added_back = plan("shop", Some(&both), &live);
        assert_eq!(added_back.steps, []);
        assert_eq!(added_back.orphaned, []);
        // Deleting a project of orphaning environments touches nothing.
        assert_eq!(plan("shop", None, &live).steps, []);
    }

    #[test]
    fn a_removed_environment_that_deletes_its_namespace_deletes_it() {
        let live = BTreeMap::from([
            ("shop-dev".to_owned(), labelled("shop", "dev", "Orphan")),
            ("shop-tmp".to_owned(), labelled("shop", "tmp", DELETE)),
            (
                "shop-old".to_owned(),
                Live {
                    terminating: true,
                    ..labelled("shop", "old", DELETE)
                },
            ),
        ]);
        let with_tmp = spec(vec![
            environment("dev", "shop-dev", Orphan),
            environment("tmp", "shop-tmp", Delete),
        ]);
        assert!(needs_finalizer(&with_tmp));
        assert_eq!(plan("shop", Some(&with_tmp), &live).steps, []);
        let dev_only = spec(vec![environment("dev", "shop-dev", Orphan)]);
        let removed = plan("shop", Some(&dev_only), &live);
        assert_eq!(
            removed.steps,
            [Step::Delete {
                namespace: "shop-tmp".into(),
            }]
        );
        assert_eq!(removed.orphaned, []);
        // Deleting the project deletes only what deletes with it.
        let deleted = plan("shop", None, &live);
        assert_eq!(
            deleted.steps,
            [Step::Delete {
                namespace: "shop-tmp".into(),
            }]
        );
        assert_eq!(
            deleted.orphaned,
            [OrphanedNamespace {
                namespace: "shop-dev".into(),
                environment: "dev".into(),
            }]
        );
    }

    #[test]
    fn an_environment_keeps_the_quota_and_limits_it_sets_in_its_namespace() {
        use k8s_openapi::api::core::v1::LimitRangeItem;
        use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
        let quantity = |q: &str| Quantity(q.to_owned());
        let prod = Environment {
            quota: BTreeMap::from([
                ("requests.memory".to_owned(), quantity("8Gi")),
                ("pods".to_owned(), quantity("30")),
            ]),
            limits: vec![LimitRangeItem {
                type_: "Container".to_owned(),
                default_request: Some(BTreeMap::from([("memory".to_owned(), quantity("64Mi"))])),
                ..LimitRangeItem::default()
            }],
            ..environment("prod", "shop-prod", Orphan)
        };
        let (quota, limits) = limits_of("shop", &prod);
        let quota = quota.expect("a quota");
        assert_eq!(quota.metadata.name.as_deref(), Some("appbahn"));
        assert_eq!(
            quota.metadata.labels.expect("labels"),
            BTreeMap::from([
                (
                    "app.kubernetes.io/managed-by".to_owned(),
                    "appbahn".to_owned()
                ),
                ("appbahn.cloud/project".to_owned(), "shop".to_owned()),
                ("appbahn.cloud/environment".to_owned(), "prod".to_owned()),
            ])
        );
        assert_eq!(quota.spec.expect("a spec").hard, Some(prod.quota.clone()));
        let limits = limits.expect("limits");
        assert_eq!(limits.metadata.name.as_deref(), Some("appbahn"));
        assert_eq!(limits.spec.expect("a spec").limits, prod.limits);
        // An environment that sets neither keeps neither.
        let dev = environment("dev", "shop-dev", Orphan);
        assert_eq!(limits_of("shop", &dev), (None, None));
        // Only the namespaces in place keep them: not another project's.
        let shop = spec(vec![
            prod.clone(),
            environment("dev", "billing-dev", Orphan),
        ]);
        let live = BTreeMap::from([(
            "billing-dev".to_owned(),
            labelled("billing", "dev", "Orphan"),
        )]);
        let plan = plan("shop", Some(&shop), &live);
        assert_eq!(plan.in_place, [("shop-prod".to_owned(), prod)]);
    }

    #[test]
    fn a_removed_environment_keeps_its_quota_while_orphaned() {
        let live = BTreeMap::from([("shop-prod".to_owned(), labelled("shop", "prod", "Orphan"))]);
        let removed = plan("shop", Some(&spec(vec![])), &live);
        // Nothing touches the orphaned namespace, its quota included.
        assert_eq!(removed.steps, []);
        assert_eq!(removed.in_place, []);
        assert_eq!(removed.orphaned.len(), 1);
    }

    #[test]
    fn an_environment_whose_policy_changes_is_annotated_again() {
        let live = BTreeMap::from([("shop-tmp".to_owned(), labelled("shop", "tmp", DELETE))]);
        let kept = spec(vec![environment("tmp", "shop-tmp", Orphan)]);
        assert_eq!(
            plan("shop", Some(&kept), &live).steps,
            [Step::Label {
                namespace: "shop-tmp".into(),
                environment: "tmp".into(),
                policy: Orphan,
                resource_version: Some("7".into()),
            }]
        );
    }
}
