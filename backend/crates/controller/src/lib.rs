//! AppBahn's controller. It checks each `ResourceTemplate`, with the
//! `Contract`s it provides, generates the template's CRD with the roles that
//! make it usable, keeps that CRD as generated, and reports in the
//! template's status whether it was accepted, whether the operator CRDs it
//! requires are installed, and its instances. The instances of each accepted
//! template's kind are rendered and applied once those CRDs are installed,
//! kept in sync, write their outputs to a binding Secret per contract, and
//! report `RequirementsMet`, `Rendered` and `Ready`. A resource of a template
//! with a tenancy can be granted to other namespaces, and renders a tenant
//! for each claim on it. The UI reads the kinds accepted templates observe
//! through one role the controller keeps. Each environment of a `Project`
//! gets a namespace labelled with its project and environment.

pub mod apply;
pub mod compat;
pub mod conflict;
pub mod crd;
pub mod dependencies;
pub(crate) mod fanout;
pub mod instances;
pub mod observed;
pub mod projects;
pub mod rbac;
pub mod reconcile;
pub mod requirements;
pub(crate) mod secrets;
pub mod sharing;
pub(crate) mod status;
pub mod volumes;
pub(crate) mod watching;

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Duration;

use appbahn_api::{Contract, FIELD_MANAGER, ResourceClaim, ResourceTemplate};
use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1::Secret;
use k8s_openapi::api::rbac::v1::ClusterRole;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{FieldsV1, ManagedFieldsEntry};
use kube::api::{Patch, PatchParams};
use kube::runtime::wait::{await_condition, conditions};
use kube::{Api, Client, CustomResourceExt, Error, Resource, ResourceExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// A Secret's keys and values, each value as text.
fn secret_text(secret: Secret) -> BTreeMap<String, String> {
    secret
        .data
        .unwrap_or_default()
        .into_iter()
        .map(|(k, ByteString(v))| (k, String::from_utf8_lossy(&v).into_owned()))
        .collect()
}

/// The annotation on each object of [`manifests`]: the version of AppBahn
/// that applied it.
pub const VERSION_ANNOTATION: &str = "appbahn.cloud/version";

/// This build's version.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The variable that sets [`retry`], in seconds.
pub const RETRY_VARIABLE: &str = "APPBAHN_CONTROLLER_RETRY_SECONDS";

/// How long the controller waits before it looks again at what no event
/// reports: a failed reconcile, an instance not rendered yet, a resource
/// still in use while it is deleted, a rendered kind the API server does not
/// serve yet, and the instances of kinds no template generates any more.
/// Five seconds, unless [`RETRY_VARIABLE`] sets it.
pub fn retry() -> Duration {
    static RETRY: OnceLock<Duration> = OnceLock::new();
    *RETRY.get_or_init(|| {
        let value = std::env::var(RETRY_VARIABLE).ok();
        retry_from(value.as_deref()).unwrap_or_else(|| {
            tracing::warn!(value = ?value, "{RETRY_VARIABLE} is not a number of seconds above 0; using 5");
            DEFAULT_RETRY
        })
    })
}

const DEFAULT_RETRY: Duration = Duration::from_secs(5);

/// The retry `value` sets: the default when unset, nothing when it is not a
/// number of seconds above 0.
fn retry_from(value: Option<&str>) -> Option<Duration> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Some(DEFAULT_RETRY);
    };
    let seconds: f64 = value.parse().ok()?;
    (seconds.is_finite() && seconds > 0.0 && seconds <= 3600.0)
        .then(|| Duration::from_secs_f64(seconds))
}

/// Whether a write failed because another writer changed the object first:
/// routine, and retried at once.
fn lost_race(error: &kube::Error) -> bool {
    matches!(error, kube::Error::Api(s) if s.code == 409)
}

/// Logs a reconcile that failed and is retried: a warning, unless it only
/// lost a race with another writer.
fn log_retry(error: &kube::Error, what: &str) {
    if lost_race(error) {
        tracing::debug!(%error, "{what}");
    } else {
        tracing::warn!(%error, "{what}");
    }
}

/// The cluster-wide objects the controller needs before it runs: the CRDs of
/// `ResourceTemplate`, `Contract`, `ResourceGrant`, `ResourceClaim` and
/// `Project`, and
/// the built-in roles with the roles of the canvas layout, each annotated
/// with this build's version. The controller applies them at start; `appbahn
/// manifests` prints them, and the Helm chart holds the CRDs in its `crds/`.
pub fn manifests() -> Vec<Value> {
    let mut out: Vec<Value> = [
        ResourceTemplate::crd(),
        Contract::crd(),
        appbahn_api::resource_grant_crd(),
        ResourceClaim::crd(),
        appbahn_api::project_crd(),
    ]
    .into_iter()
    .map(|crd| {
        let mut crd = serde_json::to_value(crd).expect("the CRD serialises");
        crd["metadata"]["labels"] =
            serde_json::json!({appbahn_api::MANAGED_BY: appbahn_api::MANAGER});
        crd
    })
    .collect();
    out.extend(
        rbac::built_in()
            .iter()
            .chain(&rbac::canvas_layout())
            .chain(&[rbac::quotas()])
            .map(|r| serde_json::to_value(r).expect("the role serialises")),
    );
    for object in &mut out {
        object["metadata"]["annotations"][VERSION_ANNOTATION] = Value::from(VERSION);
    }
    out
}

/// Whether an object applied by `installed` must be left alone by `ours`:
/// only when both are versions and `installed` is the newer one. During a
/// rolling upgrade, an old replica so leaves what a new one applied.
fn newer(installed: &str, ours: &str) -> bool {
    match (
        semver::Version::parse(installed),
        semver::Version::parse(ours),
    ) {
        (Ok(installed), Ok(ours)) => installed > ours,
        _ => false,
    }
}

/// Helm's field manager. Helm creates AppBahn's CRDs from the chart's
/// `crds/` on a first install, before anything of the release, and never
/// updates them.
const HELM: &str = "helm";

/// Applies `value` with server-side apply, unless a newer AppBahn applied it.
async fn apply<K>(api: &Api<K>, value: Value) -> Result<String, kube::Error>
where
    K: Resource + Clone + std::fmt::Debug + Serialize + DeserializeOwned,
{
    let object: K = serde_json::from_value(value).expect("a manifest of its kind");
    let name = object.name_any();
    let live = api.get_opt(&name).await?;
    let installed = live.as_ref().and_then(|o| {
        o.annotations()
            .get(VERSION_ANNOTATION)
            .filter(|v| newer(v, VERSION))
            .cloned()
    });
    if let Some(installed) = installed {
        tracing::warn!(%name, %installed, ours = VERSION, "left as a newer AppBahn applied it");
    } else {
        if let Some(live) = &live {
            take_over(api, live).await;
        }
        let params = PatchParams::apply(FIELD_MANAGER).force();
        api.patch(&name, &params, &Patch::Apply(&object)).await?;
    }
    Ok(name)
}

/// Hands the fields Helm set on `live` to AppBahn's apply ([`taken_over`]).
/// Another writer may change it between the read and the write: the write
/// then reads it again and retries. When it still fails, Helm keeps the
/// fields until the controller starts again.
async fn take_over<K>(api: &Api<K>, live: &K)
where
    K: Resource + Clone + std::fmt::Debug + Serialize + DeserializeOwned,
{
    let name = live.name_any();
    let mut live = live.clone();
    for _ in 0..5 {
        let Some(managed) = live.meta().managed_fields.as_deref().and_then(taken_over) else {
            return;
        };
        let patch = serde_json::json!({"metadata": {
            "managedFields": managed,
            "resourceVersion": live.meta().resource_version,
        }});
        match api
            .patch(&name, &PatchParams::default(), &Patch::Merge(&patch))
            .await
        {
            Ok(_) => return,
            Err(kube::Error::Api(s)) if s.code == 409 => match api.get_opt(&name).await {
                Ok(Some(again)) => live = again,
                _ => break,
            },
            Err(error) => {
                tracing::warn!(%name, %error, "the fields Helm set stay Helm's");
                return;
            }
        }
    }
    tracing::warn!(%name, "the fields Helm set stay Helm's: the object keeps changing");
}

/// `managed` with the fields Helm set recorded as AppBahn's apply, or
/// nothing when Helm set none. An apply never removes a field another
/// manager also set, so without this a newer controller could not remove
/// from its CRDs what Helm created them with.
fn taken_over(managed: &[ManagedFieldsEntry]) -> Option<Vec<ManagedFieldsEntry>> {
    let main = |m: &ManagedFieldsEntry| m.subresource.as_deref().unwrap_or_default().is_empty();
    let helm = |m: &ManagedFieldsEntry| main(m) && m.manager.as_deref() == Some(HELM);
    let ours = |m: &ManagedFieldsEntry| {
        main(m)
            && m.manager.as_deref() == Some(FIELD_MANAGER)
            && m.operation.as_deref() == Some("Apply")
    };
    if !managed.iter().any(helm) {
        return None;
    }
    let mut fields = Value::Object(serde_json::Map::new());
    let mut entry: Option<ManagedFieldsEntry> = None;
    let mut out = Vec::new();
    for m in managed {
        if helm(m) || ours(m) {
            // Field sets are trees of objects: a merge patch adds one to
            // another.
            if let Some(FieldsV1(f)) = &m.fields_v1 {
                json_patch::merge(&mut fields, f);
            }
            entry.get_or_insert_with(|| m.clone());
        } else {
            out.push(m.clone());
        }
    }
    out.push(ManagedFieldsEntry {
        manager: Some(FIELD_MANAGER.to_owned()),
        operation: Some("Apply".to_owned()),
        fields_v1: Some(FieldsV1(fields)),
        ..entry?
    });
    Some(out)
}

/// Applies [`manifests`] and waits until the API server serves AppBahn's
/// own kinds.
pub async fn install(client: &Client) -> Result<(), kube::Error> {
    let crds = Api::<CustomResourceDefinition>::all(client.clone());
    let roles = Api::<ClusterRole>::all(client.clone());
    let mut names = Vec::new();
    for value in manifests() {
        if value["kind"] == "CustomResourceDefinition" {
            names.push(apply(&crds, value).await?);
        } else {
            apply(&roles, value).await?;
        }
    }
    for name in names {
        let established = await_condition(crds.clone(), &name, conditions::is_crd_established());
        match tokio::time::timeout(Duration::from_secs(60), established).await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => tracing::warn!(crd = %name, error = %e, "waiting for a CRD failed"),
            Err(_) => tracing::warn!(crd = %name, "a CRD is not established after 60 seconds"),
        }
    }
    Ok(())
}

/// Connects to the cluster of the current kubeconfig, or the one the
/// process runs in, and runs the controller there.
pub async fn start() -> Result<(), kube::Error> {
    run(Client::try_default().await?).await
}

/// Installs [`manifests`], then runs the controller until a signal stops it.
pub async fn run(client: Client) -> Result<(), kube::Error> {
    install(&client).await?;
    tracing::info!("controller running");
    tokio::join!(reconcile::run(client.clone()), projects::run(client));
    Ok(())
}

/// Adds each finalizer of `wanted` that is `true` to the object, and
/// removes each that is `false`, in one write, unless it already has them
/// as wanted.
async fn set_finalizers<K>(api: &Api<K>, object: &K, wanted: &[(&str, bool)]) -> Result<(), Error>
where
    K: kube::Resource + Clone + serde::de::DeserializeOwned + std::fmt::Debug,
{
    let current = object.finalizers();
    let mut finalizers: Vec<String> = current
        .iter()
        .filter(|f| !wanted.iter().any(|(w, on)| !on && w == f))
        .cloned()
        .collect();
    for (finalizer, on) in wanted {
        if *on && !finalizers.iter().any(|f| f == finalizer) {
            finalizers.push((*finalizer).to_owned());
        }
    }
    if finalizers == current {
        return Ok(());
    }
    let patch = json!({"metadata": {
        "finalizers": finalizers,
        "resourceVersion": object.resource_version(),
    }});
    written(
        api.patch(
            &object.name_any(),
            &PatchParams::default(),
            &Patch::Merge(&patch),
        )
        .await,
    )
}

/// The parameters of a create or replace by AppBahn's field manager.
pub(crate) fn created_as_manager() -> kube::api::PostParams {
    kube::api::PostParams {
        field_manager: Some(appbahn_api::FIELD_MANAGER.to_owned()),
        ..kube::api::PostParams::default()
    }
}

/// A write's result, with an object deleted meanwhile as no error.
pub(crate) fn written<T>(result: Result<T, Error>) -> Result<(), Error> {
    match result {
        Ok(_) => Ok(()),
        Err(Error::Api(s)) if s.code == 404 => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_retry_is_five_seconds_unless_set_to_seconds_above_zero() {
        assert_eq!(retry_from(None), Some(Duration::from_secs(5)));
        assert_eq!(retry_from(Some(" ")), Some(Duration::from_secs(5)));
        assert_eq!(retry_from(Some("1")), Some(Duration::from_secs(1)));
        assert_eq!(retry_from(Some("0.5")), Some(Duration::from_millis(500)));
        for wrong in ["0", "-1", "soon", "NaN", "inf", "7200"] {
            assert_eq!(retry_from(Some(wrong)), None, "{wrong}");
        }
    }

    #[test]
    fn the_manifests_are_the_five_crds_the_built_in_roles_and_their_parts() {
        let kinds: Vec<_> = manifests()
            .iter()
            .map(|m| {
                format!(
                    "{}/{}",
                    m["kind"].as_str().unwrap_or(""),
                    m["metadata"]["name"].as_str().unwrap_or("")
                )
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "CustomResourceDefinition/resourcetemplates.appbahn.cloud",
                "CustomResourceDefinition/contracts.appbahn.cloud",
                "CustomResourceDefinition/resourcegrants.appbahn.cloud",
                "CustomResourceDefinition/resourceclaims.appbahn.cloud",
                "CustomResourceDefinition/projects.appbahn.cloud",
                "ClusterRole/viewer",
                "ClusterRole/developer",
                "ClusterRole/maintainer",
                "ClusterRole/appbahn:canvas-layout:view",
                "ClusterRole/appbahn:canvas-layout:edit",
                "ClusterRole/appbahn:quotas:view",
            ]
        );
    }

    #[test]
    fn every_manifest_carries_the_version_that_applies_it() {
        for m in manifests() {
            assert_eq!(
                m["metadata"]["annotations"][VERSION_ANNOTATION], VERSION,
                "{m}"
            );
        }
    }

    fn entry(
        manager: &str,
        operation: &str,
        subresource: Option<&str>,
        fields: Value,
    ) -> ManagedFieldsEntry {
        ManagedFieldsEntry {
            api_version: Some("apiextensions.k8s.io/v1".to_owned()),
            fields_type: Some("FieldsV1".to_owned()),
            fields_v1: Some(FieldsV1(fields)),
            manager: Some(manager.to_owned()),
            operation: Some(operation.to_owned()),
            subresource: subresource.map(str::to_owned),
            time: None,
        }
    }

    #[test]
    fn the_fields_helm_set_become_the_controllers_apply() {
        let status = entry(
            "kube-apiserver",
            "Update",
            Some("status"),
            serde_json::json!({"f:status": {".": {}}}),
        );
        let helm = entry(
            HELM,
            "Apply",
            None,
            serde_json::json!({"f:spec": {"f:group": {}, "f:names": {"f:kind": {}}}}),
        );
        let ours = entry(
            FIELD_MANAGER,
            "Apply",
            None,
            serde_json::json!({"f:metadata": {"f:labels": {}}, "f:spec": {"f:names": {"f:plural": {}}}}),
        );
        let taken = taken_over(&[helm.clone(), status.clone(), ours]).expect("Helm set fields");
        assert_eq!(
            taken,
            [
                status.clone(),
                entry(
                    FIELD_MANAGER,
                    "Apply",
                    None,
                    serde_json::json!({
                        "f:metadata": {"f:labels": {}},
                        "f:spec": {"f:group": {}, "f:names": {"f:kind": {}, "f:plural": {}}},
                    }),
                ),
            ]
        );
        // Helm's create, without an apply of AppBahn yet.
        let taken = taken_over(std::slice::from_ref(&helm)).expect("Helm set fields");
        assert_eq!(
            taken,
            [ManagedFieldsEntry {
                manager: Some(FIELD_MANAGER.to_owned()),
                ..helm
            }]
        );
        assert_eq!(taken_over(&[status]), None);
    }

    #[test]
    fn only_a_newer_version_keeps_the_controller_from_applying() {
        assert!(newer("0.3.0", "0.2.9"));
        assert!(newer("1.0.0", "1.0.0-rc.1"));
        assert!(!newer("0.2.9", "0.3.0"));
        assert!(!newer("0.3.0", "0.3.0"));
        // Anything that is not a version is replaced.
        assert!(!newer("unknown", "0.3.0"));
        assert!(!newer("", "0.3.0"));
    }
}
