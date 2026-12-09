//! AppBahn's controller. It checks each `ResourceTemplate`, with the
//! `Contract`s it provides, generates the template's CRD with the roles that
//! make it usable, keeps that CRD as generated, and reports in the
//! template's status whether it was accepted, whether the operator CRDs it
//! requires are installed, and its instances. The instances of each accepted
//! template's kind are rendered and applied once those CRDs are installed,
//! kept in sync, write their outputs to a binding Secret per contract, and
//! report `RequirementsMet`, `Rendered` and `Ready`.

pub mod apply;
pub mod compat;
pub mod conflict;
pub mod crd;
pub mod instances;
pub mod rbac;
pub mod reconcile;
pub mod requirements;

use std::time::Duration;

use appbahn_api::{Contract, FIELD_MANAGER, ResourceTemplate};
use k8s_openapi::api::rbac::v1::ClusterRole;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::api::{Patch, PatchParams};
use kube::runtime::wait::{await_condition, conditions};
use kube::{Api, Client, CustomResourceExt, Resource, ResourceExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The annotation on each object of [`manifests`]: the version of AppBahn
/// that applied it.
pub const VERSION_ANNOTATION: &str = "appbahn.cloud/version";

/// This build's version.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The cluster-wide objects the controller needs before it runs: the CRDs of
/// `ResourceTemplate` and `Contract`, and the built-in roles, each annotated
/// with this build's version. The controller applies them at start; `appbahn
/// manifests` prints them.
pub fn manifests() -> Vec<Value> {
    let mut out: Vec<Value> = [ResourceTemplate::crd(), Contract::crd()]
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

/// Applies `value` with server-side apply, unless a newer AppBahn applied it.
async fn apply<K>(api: &Api<K>, value: Value) -> Result<String, kube::Error>
where
    K: Resource + Clone + std::fmt::Debug + Serialize + DeserializeOwned,
{
    let object: K = serde_json::from_value(value).expect("a manifest of its kind");
    let name = object.name_any();
    let installed = api.get_opt(&name).await?.and_then(|o| {
        o.annotations()
            .get(VERSION_ANNOTATION)
            .filter(|v| newer(v, VERSION))
            .cloned()
    });
    if let Some(installed) = installed {
        tracing::warn!(%name, %installed, ours = VERSION, "left as a newer AppBahn applied it");
    } else {
        let params = PatchParams::apply(FIELD_MANAGER).force();
        api.patch(&name, &params, &Patch::Apply(&object)).await?;
    }
    Ok(name)
}

/// Applies [`manifests`] and waits until the API server serves
/// `ResourceTemplate` and `Contract`.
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
    reconcile::run(client).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifests_are_the_two_crds_and_the_three_built_in_roles() {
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
                "ClusterRole/viewer",
                "ClusterRole/developer",
                "ClusterRole/maintainer",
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
