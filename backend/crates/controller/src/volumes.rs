//! An instance's volumes: the PersistentVolumeClaims its template renders.
//! The instance's status lists each with its requested and actual capacity,
//! its StorageClass and the PersistentVolume it is bound to. The volumes an
//! operator creates for an instance are the operator's, and AppBahn does not
//! track them: the template maps `deletionPolicy` into the operator's object
//! where the operator has a setting for it, and their data is protected by
//! the operator's backups or not at all.
//!
//! What deleting the instance does to its own volumes follows its
//! `deletionPolicy`. With `Retain`, the PersistentVolume of each claim is set
//! to `Retain` as soon as it is bound, and annotated with the instance, so
//! its data outlives the claim. With `Delete`, a finalizer holds the instance
//! until every PersistentVolume of its claims is set to `Delete`, so it goes
//! with its claim.

use std::collections::{BTreeMap, BTreeSet};

use appbahn_api::{
    DELETE, RETAIN, RETAINED_FROM, RenderedObject, ResourceTemplateSpec, VolumeStatus,
};
use appbahn_template::storage;
use k8s_openapi::api::core::v1::{PersistentVolume, PersistentVolumeClaim};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use kube::api::{Patch, PatchParams};
use kube::{Api, Client, Error, ResourceExt};
use serde_json::{Value, json};

/// The reasons of the conditions about volumes.
pub mod reason {
    /// `deletionPolicy` is `Delete`: deleting the instance deletes its data.
    pub const DELETION_POLICY_DELETE: &str = "DeletionPolicyDelete";
    /// Deleting the instance keeps its data on retained PersistentVolumes.
    pub const RETAINED_VOLUMES: &str = "RetainedVolumes";
    /// The instance's data is on its operator's volumes, of which AppBahn
    /// keeps no copy, and the instance has no backup target.
    pub const NO_BACKUP_TARGET: &str = "NoBackupTarget";
    /// The operator keeps the data in backups, in the bucket of the
    /// instance's `backup` slot.
    pub const BACKUP_TARGET: &str = "BackupTarget";
}

/// The `deletionPolicy` of an instance, as JSON: its own, or its template's
/// default.
pub fn policy<'a>(template: &ResourceTemplateSpec, instance: &'a Value) -> &'a str {
    instance["spec"]["deletionPolicy"]
        .as_str()
        .unwrap_or_else(|| storage::deletion_policy(template))
}

/// A condition's status, reason and message.
pub type Protection = (&'static str, &'static str, &'static str);

/// The [`appbahn_api::DATA_PROTECTED`] condition of an instance, as
/// `(status, reason, message)`: whether deleting it keeps its data. An
/// instance reports it when its template is stateful or its
/// `deletionPolicy` is `Retain`. `backed_up` says whether the instance
/// fills the slot its template restores backups from.
pub fn protection(template: &ResourceTemplateSpec, policy: &str, backed_up: bool) -> Protection {
    if policy == DELETE {
        (
            "False",
            reason::DELETION_POLICY_DELETE,
            "deletionPolicy is Delete: deleting the instance deletes its data",
        )
    } else if template.renders_volumes() {
        (
            "True",
            reason::RETAINED_VOLUMES,
            "deleting the instance keeps its volumes' data on PersistentVolumes set to Retain",
        )
    } else if backed_up {
        (
            "True",
            reason::BACKUP_TARGET,
            "deleting the instance leaves its data to its operator, which keeps it in backups, in the bucket of the slot backup",
        )
    } else {
        (
            "False",
            reason::NO_BACKUP_TARGET,
            "deleting the instance leaves its data to its operator: AppBahn keeps no copy, and the instance has no backup target",
        )
    }
}

/// The claims of an instance in `namespace` among `objects`, the objects it
/// rendered, that exist, ordered by name.
pub async fn claims(
    client: &Client,
    namespace: &str,
    objects: &[RenderedObject],
) -> Result<Vec<PersistentVolumeClaim>, Error> {
    let api = Api::<PersistentVolumeClaim>::namespaced(client.clone(), namespace);
    let names: BTreeSet<&str> = objects
        .iter()
        .filter(|o| o.group().is_empty() && o.kind == "PersistentVolumeClaim")
        .map(|o| o.name.as_str())
        .collect();
    let mut found = Vec::new();
    for name in names {
        if let Some(claim) = api.get_opt(name).await? {
            found.push(claim);
        }
    }
    Ok(found)
}

/// The claims as the instance's status lists them.
pub fn statuses(claims: &[PersistentVolumeClaim]) -> Vec<VolumeStatus> {
    claims
        .iter()
        .map(|claim| {
            let spec = claim.spec.as_ref();
            VolumeStatus {
                claim: claim.name_any(),
                requested: quantity(
                    spec.and_then(|s| s.resources.as_ref())
                        .and_then(|r| r.requests.as_ref()),
                ),
                capacity: quantity(claim.status.as_ref().and_then(|s| s.capacity.as_ref())),
                storage_class: spec
                    .and_then(|s| s.storage_class_name.clone())
                    .filter(|c| !c.is_empty()),
                volume: spec
                    .and_then(|s| s.volume_name.clone())
                    .filter(|v| !v.is_empty()),
            }
        })
        .collect()
}

/// The `storage` entry of a list of resources, such as a claim's requests.
fn quantity(list: Option<&BTreeMap<String, Quantity>>) -> Option<String> {
    list.and_then(|l| l.get("storage")).map(|q| q.0.clone())
}

/// Sets the PersistentVolume of each bound claim to `Retain`, annotated
/// with `origin`, the instance, unless it already is.
pub async fn retain(
    client: &Client,
    claims: &[PersistentVolumeClaim],
    origin: &str,
) -> Result<(), Error> {
    let api = Api::<PersistentVolume>::all(client.clone());
    for volume in statuses(claims).iter().filter_map(|v| v.volume.as_deref()) {
        let Some(pv) = api.get_opt(volume).await? else {
            continue;
        };
        let retained = pv
            .spec
            .as_ref()
            .and_then(|s| s.persistent_volume_reclaim_policy.as_deref())
            == Some(RETAIN);
        let annotated = pv.annotations().get(RETAINED_FROM).map(String::as_str) == Some(origin);
        if retained && annotated {
            continue;
        }
        tracing::info!(%volume, %origin, "retaining a volume");
        let patch = json!({
            "metadata": {"annotations": {RETAINED_FROM: origin}},
            "spec": {"persistentVolumeReclaimPolicy": RETAIN},
        });
        patched(
            api.patch(volume, &PatchParams::default(), &Patch::Merge(&patch))
                .await,
        )?;
    }
    Ok(())
}

/// Sets each of these PersistentVolumes to `Delete`, unless it already is
/// or is gone, so it goes with its claim, or at once when its claim is
/// gone.
pub async fn purge(client: &Client, volumes: &BTreeSet<String>) -> Result<(), Error> {
    let api = Api::<PersistentVolume>::all(client.clone());
    for volume in volumes {
        let Some(pv) = api.get_opt(volume).await? else {
            continue;
        };
        let policy = pv
            .spec
            .as_ref()
            .and_then(|s| s.persistent_volume_reclaim_policy.as_deref());
        if policy == Some(DELETE) {
            continue;
        }
        tracing::info!(%volume, "purging a retained volume");
        let patch = json!({"spec": {"persistentVolumeReclaimPolicy": DELETE}});
        patched(
            api.patch(volume, &PatchParams::default(), &Patch::Merge(&patch))
                .await,
        )?;
    }
    Ok(())
}

/// A patch's result, with an object deleted meanwhile as no error.
fn patched<T>(result: Result<T, Error>) -> Result<(), Error> {
    match result {
        Ok(_) => Ok(()),
        Err(Error::Api(s)) if s.code == 404 => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(name: &str) -> PersistentVolumeClaim {
        serde_json::from_value(json!({
            "metadata": {"name": name},
            "spec": {
                "storageClassName": "fast",
                "volumeName": format!("pv-{name}"),
                "resources": {"requests": {"storage": "2Gi"}},
            },
            "status": {"capacity": {"storage": "1Gi"}},
        }))
        .expect("a claim")
    }

    #[test]
    fn a_volume_lists_its_requested_and_actual_capacity_class_and_volume() {
        assert_eq!(
            statuses(&[claim("data")]),
            [VolumeStatus {
                claim: "data".into(),
                requested: Some("2Gi".into()),
                capacity: Some("1Gi".into()),
                storage_class: Some("fast".into()),
                volume: Some("pv-data".into()),
            }]
        );
    }
}
