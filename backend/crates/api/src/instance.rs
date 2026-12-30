//! What every kind generated from a template shares: the fields the
//! platform reserves, the conditions, finalizers and annotations of an
//! instance and its objects, and its status.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The label, with the value `"true"`, that makes a Secret an instance's
/// parameters Secret, `<instance>-<kind>-parameters`, which holds the
/// values of its template's secret parameters: AppBahn reads no Secret of
/// that name without it.
pub const PARAMETERS_LABEL: &str = "appbahn.cloud/parameters";

/// The annotation on a rendered object naming the manifest it was rendered
/// from.
pub const MANIFEST_ANNOTATION: &str = "appbahn.cloud/manifest";

/// The annotation on an object a manifest with `forEach` rendered: the key
/// of its item, part of the object's identity.
pub const KEY_ANNOTATION: &str = "appbahn.cloud/key";

/// The condition saying whether an instance's objects were rendered and
/// applied.
pub const RENDERED: &str = "Rendered";

/// The condition saying whether every resource that fills an instance's
/// slots is ready, on the instances of a template with `requires`.
pub const DEPENDENCIES_READY: &str = "DependenciesReady";

/// The finalizer on a resource that other resources use: deleting it waits
/// until none does, unless its namespace is being deleted.
pub const IN_USE_FINALIZER: &str = "appbahn.cloud/in-use";

/// The condition saying whether an instance is ready, by its template's
/// `readyWhen`.
pub const READY: &str = "Ready";

/// The condition saying whether deleting an instance keeps its data, on
/// the instances of a stateful template and on those whose deletion policy
/// is [`RETAIN`].
pub const DATA_PROTECTED: &str = "DataProtected";

/// The field of a generated kind's spec that says what deleting an instance
/// does to its data: [`RETAIN`] or [`DELETE`].
pub const DELETION_POLICY: &str = "deletionPolicy";

/// The deletion policy that keeps an instance's data, the default of a
/// stateful template.
pub const RETAIN: &str = "Retain";

/// The deletion policy that deletes an instance's data with it.
pub const DELETE: &str = "Delete";

/// The finalizer on an instance whose deletion policy is `Delete`: deleting
/// it first makes its volumes' PersistentVolumes go with their claims.
pub const VOLUMES_FINALIZER: &str = "appbahn.cloud/volumes";

/// The finalizer on an instance that fills a slot with a resource of
/// another namespace: deleting it first deletes its claims there.
pub const CLAIMS_FINALIZER: &str = "appbahn.cloud/claims";

/// The annotation on a PersistentVolume AppBahn keeps after its claim is
/// deleted, naming the instance it held the data of, as
/// `<namespace>/<kind>/<name>`.
pub const RETAINED_FROM: &str = "appbahn.cloud/retained-from";

/// Whether the `Ready` condition of an object, as JSON, is true.
pub fn is_ready(object: &Value) -> bool {
    object["status"]["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| c["type"] == READY && c["status"] == "True")
}

/// One output as an instance's status lists it: its key, whether it is
/// secret, and the value of one that is not. A secret value is only ever in
/// the binding Secret.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OutputStatus {
    /// The key, such as `host`.
    pub name: String,
    /// Whether the value is secret.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required))]
    pub secret: bool,
    /// The value, for a key that is not secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl OutputStatus {
    /// The outputs a generated kind's status lists, skipping any entry it
    /// cannot read.
    pub fn from_status(status: &Value) -> Vec<OutputStatus> {
        listed(status, "outputs")
    }
}

/// The entries of the list `field` of a status, skipping any it cannot
/// read.
fn listed<T: serde::de::DeserializeOwned>(status: &Value, field: &str) -> Vec<T> {
    status[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| serde_json::from_value(o.clone()).ok())
        .collect()
}

/// An object an instance rendered and applied, as its status lists it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RenderedObject {
    /// Its `apiVersion`, such as `v1` or `apps/v1`.
    pub api_version: String,
    /// Its kind, such as `ConfigMap`.
    pub kind: String,
    /// Its name, in the instance's namespace.
    pub name: String,
    /// The id of the manifest it was rendered from.
    pub manifest: String,
    /// The key of its item, for a manifest with `forEach`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl RenderedObject {
    /// The rendered objects a generated kind's status lists, skipping any
    /// entry it cannot read.
    pub fn from_status(status: &Value) -> Vec<RenderedObject> {
        listed(status, "objects")
    }

    /// The group of its `apiVersion`: empty for the core group.
    pub fn group(&self) -> &str {
        self.api_version
            .split_once('/')
            .map_or("", |(group, _)| group)
    }

    /// Whether `other` is the same object: the same group, kind and name.
    /// The API version may differ, as one object is served at several.
    pub fn same_object(&self, other: &RenderedObject) -> bool {
        self.group() == other.group() && self.kind == other.kind && self.name == other.name
    }
}

/// What fills one slot of an instance, or one entry of a list slot, as its
/// status lists it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub struct DependencyStatus {
    /// The slot.
    pub slot: String,
    /// The entry's name, in a list slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// The kind of the resource that fills it.
    pub kind: String,
    /// Its name, in the instance's namespace, or in `namespace`.
    pub name: String,
    /// Its namespace, for a resource another namespace grants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// The claim in that namespace that holds the instance's tenant, for a
    /// granted resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<String>,
    /// The Secret in the instance's namespace that the tenant's credentials
    /// are copied to, for a granted resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_secret: Option<String>,
    /// Whether it is ready.
    #[serde(default)]
    pub ready: bool,
}

impl DependencyStatus {
    /// What fills the slots of an instance, as its status lists them,
    /// skipping any entry it cannot read.
    pub fn from_status(status: &Value) -> Vec<DependencyStatus> {
        listed(status, "dependencies")
    }
}

/// A PersistentVolumeClaim an instance renders, as its status lists it.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct VolumeStatus {
    /// The claim's name, in the instance's namespace.
    pub claim: String,
    /// The capacity it requests, such as `10Gi`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested: Option<String>,
    /// The capacity its volume has, once bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<String>,
    /// Its StorageClass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_class: Option<String>,
    /// The PersistentVolume it is bound to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
}

impl VolumeStatus {
    /// The volumes a generated kind's status lists, skipping any entry it
    /// cannot read.
    pub fn from_status(status: &Value) -> Vec<VolumeStatus> {
        listed(status, "volumes")
    }
}

/// A resource that uses another, as the used one's status lists it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
pub struct Consumer {
    /// Its kind.
    pub kind: String,
    /// Its name.
    pub name: String,
    /// Its namespace, for a consumer in another namespace, through a claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
}

/// A claim on a shared resource, as the resource's status lists it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClaimEntry {
    /// The claim's name, in the resource's namespace.
    pub name: String,
    /// The consumer it holds a tenant for.
    pub consumer: Consumer,
    /// Whether its tenant is ready.
    #[serde(default)]
    pub ready: bool,
}

/// The schema of the status every generated kind shares: its conditions,
/// the generation they describe, the template and the template version that
/// last rendered it, the objects it rendered, the name of its binding Secret,
/// its outputs (the values of those that are not secret), the resources
/// that use it, its volumes and the claims on it.
pub fn generated_status_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "conditions": {
                "type": "array",
                "x-kubernetes-list-type": "map",
                "x-kubernetes-list-map-keys": ["type"],
                "items": {
                    "type": "object",
                    "required": ["type", "status", "lastTransitionTime"],
                    "properties": {
                        "type": {"type": "string"},
                        "status": {"type": "string", "enum": ["True", "False", "Unknown"]},
                        "reason": {"type": "string"},
                        "message": {"type": "string"},
                        "lastTransitionTime": {"type": "string", "format": "date-time"},
                        "observedGeneration": {"type": "integer", "format": "int64"},
                    },
                },
            },
            "observedGeneration": {"type": "integer", "format": "int64"},
            "template": {"type": "string"},
            "templateVersion": {"type": "string"},
            "objects": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["apiVersion", "kind", "name", "manifest"],
                    "properties": {
                        "apiVersion": {"type": "string"},
                        "kind": {"type": "string"},
                        "name": {"type": "string"},
                        "manifest": {"type": "string"},
                        "key": {"type": "string"},
                    },
                },
            },
            "bindingSecret": {"type": "string"},
            "outputs": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["name", "secret"],
                    "properties": {
                        "name": {"type": "string"},
                        "secret": {"type": "boolean"},
                        "value": {"type": "string"},
                    },
                },
            },
            "dependencies": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["slot", "kind", "name", "ready"],
                    "properties": {
                        "slot": {"type": "string"},
                        "entry": {"type": "string"},
                        "kind": {"type": "string"},
                        "name": {"type": "string"},
                        "namespace": {"type": "string"},
                        "claim": {"type": "string"},
                        "bindingSecret": {"type": "string"},
                        "ready": {"type": "boolean"},
                    },
                },
            },
            "volumes": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["claim"],
                    "properties": {
                        "claim": {"type": "string"},
                        "requested": {"type": "string"},
                        "capacity": {"type": "string"},
                        "storageClass": {"type": "string"},
                        "volume": {"type": "string"},
                    },
                },
            },
            "usedBy": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["kind", "name"],
                    "properties": {
                        "kind": {"type": "string"},
                        "name": {"type": "string"},
                        "namespace": {"type": "string"},
                    },
                },
            },
            "claims": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["name", "consumer", "ready"],
                    "properties": {
                        "name": {"type": "string"},
                        "consumer": {
                            "type": "object",
                            "required": ["kind", "name"],
                            "properties": {
                                "kind": {"type": "string"},
                                "name": {"type": "string"},
                                "namespace": {"type": "string"},
                            },
                        },
                        "ready": {"type": "boolean"},
                    },
                },
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resource_is_ready_by_its_ready_condition() {
        let object = |status: &str| serde_json::json!({"status": {"conditions": [{"type": "Ready", "status": status}]}});
        assert!(is_ready(&object("True")));
        assert!(!is_ready(&object("False")));
        assert!(!is_ready(&serde_json::json!({})));
    }
}
