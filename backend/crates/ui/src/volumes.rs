//! The claims of an instance, for its Volumes section: those it rendered,
//! which its status lists as the controller last read them, and those the
//! objects it rendered own, such as a database operator's or a
//! StatefulSet's, which the walk down owner references finds. Each reads
//! live from the shared cache when the person may list claims; the
//! status alone says nothing of the others, so without that permission
//! only the rendered ones show.

use appbahn_api::VolumeStatus;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::workloads::{Found, Health, Owner};

/// One claim of an instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    /// The claim's name, in the instance's namespace.
    pub claim: String,
    /// The object that owns it, for a claim the instance did not render
    /// itself, such as an operator's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<Owner>,
    /// The capacity it requests, such as `10Gi`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested: Option<String>,
    /// The capacity its volume has, once bound.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity: Option<String>,
    /// Its StorageClass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_class: Option<String>,
    /// Its access modes, such as `ReadWriteOnce`; empty when it is not read
    /// live.
    pub access_modes: Vec<String>,
    /// Its phase, such as `Bound`, when it is read live.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Healthy once bound, Degraded when its volume is lost, else
    /// Progressing; Missing when the instance rendered it and the cluster
    /// does not hold it; null when it is not read live.
    #[schema(required)]
    pub health: Option<Health>,
    /// The PersistentVolume it is bound to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    /// Whether its PersistentVolume outlives it, its reclaim policy being
    /// `Retain`, as deleting its namespace leaves it; known when it is read
    /// live and the cluster holds its PersistentVolume.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retained: Option<bool>,
}

/// The volumes of an instance whose status lists `listed` and whose walk
/// found `found`: those listed first, then the claims found and not
/// listed, each once. With `live`, the person may list claims: each reads
/// from the cache, over what the status says, and the claims the rendered
/// objects own show; without it, only those listed show, as listed.
pub fn of(listed: Vec<VolumeStatus>, found: &[Found<'_>], live: bool) -> Vec<Volume> {
    let mut volumes: Vec<Volume> = listed.into_iter().map(from_status).collect();
    if !live {
        return volumes;
    }
    for (name, object, via) in found.iter().filter_map(Found::claim) {
        let at = match volumes.iter().position(|v| v.claim == name) {
            Some(at) => at,
            None => {
                volumes.push(from_status(VolumeStatus {
                    claim: name.to_owned(),
                    requested: None,
                    capacity: None,
                    storage_class: None,
                    volume: None,
                }));
                volumes.len() - 1
            }
        };
        let volume = &mut volumes[at];
        volume.via = via.cloned();
        match object {
            Some(o) => read(volume, &o.data),
            None => volume.health = Some(Health::Missing),
        }
    }
    volumes
}

fn from_status(v: VolumeStatus) -> Volume {
    Volume {
        claim: v.claim,
        via: None,
        requested: v.requested,
        capacity: v.capacity,
        storage_class: v.storage_class,
        access_modes: Vec::new(),
        phase: None,
        health: None,
        volume: v.volume,
        retained: None,
    }
}

/// Reads the claim `data`, a claim's spec and status, into `volume`,
/// keeping what the status says where the claim says nothing.
fn read(volume: &mut Volume, data: &Value) {
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let spec = &data["spec"];
    let status = &data["status"];
    let phase = status["phase"].as_str().unwrap_or("Pending");
    volume.health = Some(match phase {
        "Bound" => Health::Healthy,
        "Lost" => Health::Degraded,
        _ => Health::Progressing,
    });
    volume.phase = Some(phase.to_owned());
    volume.access_modes = spec["accessModes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m.as_str().map(str::to_owned))
        .collect();
    let keep = |field: &mut Option<String>, value: &Value| {
        if let Some(value) = text(value) {
            *field = Some(value);
        }
    };
    keep(
        &mut volume.requested,
        &spec["resources"]["requests"]["storage"],
    );
    keep(&mut volume.capacity, &status["capacity"]["storage"]);
    keep(&mut volume.storage_class, &spec["storageClassName"]);
    keep(&mut volume.volume, &spec["volumeName"]);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::workloads::{KINDS, Node, Tree, walk};
    use appbahn_api::RenderedObject;
    use kube::api::DynamicObject;
    use serde_json::json;

    fn claim(name: &str, owner: Option<&str>, phase: &str) -> Node {
        let owners: Vec<Value> = owner
            .map(|o| {
                json!({"apiVersion": "postgresql.example.com/v1", "kind": "Cluster", "name": o, "uid": "c"})
            })
            .into_iter()
            .collect();
        let object: DynamicObject = serde_json::from_value(json!({
            "apiVersion": "v1", "kind": "PersistentVolumeClaim",
            "metadata": {"name": name, "namespace": "shop", "uid": name, "ownerReferences": owners},
            "spec": {"accessModes": ["ReadWriteOnce"], "storageClassName": "local-path",
                     "resources": {"requests": {"storage": "1Gi"}}, "volumeName": format!("pv-{name}")},
            "status": {"phase": phase, "capacity": {"storage": "1Gi"}},
        }))
        .expect("a claim");
        Node::shaped(
            KINDS
                .iter()
                .find(|s| s.kind == "PersistentVolumeClaim")
                .expect("the claims' shape"),
            Arc::new(object),
        )
    }

    fn rendered(api_version: &str, kind: &str, name: &str) -> RenderedObject {
        RenderedObject {
            api_version: api_version.to_owned(),
            kind: kind.to_owned(),
            name: name.to_owned(),
            manifest: "m".to_owned(),
            key: None,
        }
    }

    fn listed(claim: &str) -> VolumeStatus {
        VolumeStatus {
            claim: claim.to_owned(),
            requested: Some("2Gi".to_owned()),
            capacity: Some("1Gi".to_owned()),
            storage_class: Some("fast".to_owned()),
            volume: Some("pv-listed".to_owned()),
        }
    }

    #[test]
    fn rendered_and_operator_claims_show_once_each_read_live() {
        let objects = [
            rendered("v1", "PersistentVolumeClaim", "uploads"),
            rendered("v1", "PersistentVolumeClaim", "scratch"),
            rendered("postgresql.example.com/v1", "Cluster", "db"),
        ];
        // `scratch` is rendered and not in the cluster; `db-1` the Cluster
        // owns.
        let tree = Tree::new(vec![
            claim("uploads", None, "Bound"),
            claim("db-1", Some("db"), "Pending"),
        ]);
        let found = walk(&objects, &tree);
        let volumes = of(vec![listed("uploads")], &found, true);
        assert_eq!(
            serde_json::to_value(&volumes).expect("json"),
            json!([
                {"claim": "uploads", "requested": "1Gi", "capacity": "1Gi",
                 "storageClass": "local-path", "accessModes": ["ReadWriteOnce"],
                 "phase": "Bound", "health": "healthy", "volume": "pv-uploads"},
                {"claim": "scratch", "accessModes": [], "health": "missing"},
                {"claim": "db-1", "via": {"kind": "Cluster", "name": "db"},
                 "requested": "1Gi", "capacity": "1Gi", "storageClass": "local-path",
                 "accessModes": ["ReadWriteOnce"], "phase": "Pending",
                 "health": "progressing", "volume": "pv-db-1"},
            ])
        );

        // Without `list persistentvolumeclaims`, the status alone.
        let volumes = of(vec![listed("uploads")], &found, false);
        assert_eq!(
            serde_json::to_value(&volumes).expect("json"),
            json!([
                {"claim": "uploads", "requested": "2Gi", "capacity": "1Gi",
                 "storageClass": "fast", "accessModes": [], "health": null,
                 "volume": "pv-listed"},
            ])
        );
    }

    #[test]
    fn a_lost_volume_is_degraded() {
        let objects = [rendered("v1", "PersistentVolumeClaim", "uploads")];
        let tree = Tree::new(vec![claim("uploads", None, "Lost")]);
        let volumes = of(Vec::new(), &walk(&objects, &tree), true);
        assert_eq!(volumes[0].health, Some(Health::Degraded));
    }
}
