//! What `appbahn render` reads from a cluster: its templates and contracts,
//! the instance as the API server would store it, the kinds it serves, and
//! the objects and Secrets of the instance's namespace. It only reads: the
//! instance goes through a server-side dry run, which stores nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;

use appbahn_api::{Contract, ContractSpec, RequiredCrd, ResourceTemplate};
use appbahn_controller::requirements::Served;
use k8s_openapi::api::core::v1::Namespace;
use kube::api::{ApiResource, DynamicObject, GroupVersionKind, ListParams, Patch, PatchParams};
use kube::config::{KubeConfigOptions, Kubeconfig};
use kube::{Api, Client, Config, discovery};
use serde_json::Value;

/// The field manager of the dry run.
const MANAGER: &str = "appbahn-render";

/// The fields of an object's metadata only the API server sets, which a
/// dry run of a new object makes up and a real create would set otherwise.
const MADE_UP: [&str; 5] = [
    "uid",
    "resourceVersion",
    "creationTimestamp",
    "generation",
    "managedFields",
];

/// A cluster, reached as the kubeconfig's user.
pub struct Cluster {
    client: Client,
    /// The namespace of the kubeconfig's context.
    namespace: String,
    /// The API resource of each kind looked up so far, by `apiVersion` and
    /// `kind`; `None` for a kind the cluster does not serve.
    kinds: Mutex<BTreeMap<(String, String), Option<ApiResource>>>,
}

impl Cluster {
    /// The cluster of the context `context` of the kubeconfig `file`; of
    /// its current context without one, and of `KUBECONFIG` or
    /// `~/.kube/config` without a file.
    pub async fn connect(file: Option<&Path>, context: Option<&str>) -> Result<Cluster, String> {
        let options = KubeConfigOptions {
            context: context.map(str::to_owned),
            ..KubeConfigOptions::default()
        };
        let config = match file {
            Some(file) => {
                let kubeconfig = Kubeconfig::read_from(file)
                    .map_err(|e| format!("cannot read the kubeconfig {}: {e}", file.display()))?;
                Config::from_custom_kubeconfig(kubeconfig, &options).await
            }
            None => Config::from_kubeconfig(&options).await,
        }
        .map_err(|e| format!("cannot use the kubeconfig: {e}"))?;
        let namespace = config.default_namespace.clone();
        let client =
            Client::try_from(config).map_err(|e| format!("cannot reach the cluster: {e}"))?;
        Ok(Cluster {
            client,
            namespace,
            kinds: Mutex::new(BTreeMap::new()),
        })
    }

    /// The namespace of the kubeconfig's context.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// The client, for what reads the cluster as the controller does.
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// The kinds of `required` the cluster serves.
    pub async fn served(&self, required: &[RequiredCrd]) -> Result<BTreeSet<Served>, String> {
        let mut served = BTreeSet::new();
        for kind in required {
            let Some((group, version)) = kind.group_version() else {
                continue;
            };
            if self
                .resource(&kind.api_version, &kind.kind)
                .await?
                .is_some()
            {
                served.insert((group.to_owned(), version.to_owned(), kind.kind.clone()));
            }
        }
        Ok(served)
    }

    /// Every `ResourceTemplate`, as JSON.
    pub async fn templates(&self) -> Result<Vec<Value>, String> {
        let resource = ApiResource::erase::<ResourceTemplate>(&());
        let api: Api<DynamicObject> = Api::all_with(self.client.clone(), &resource);
        let list = api
            .list(&ListParams::default())
            .await
            .map_err(|e| format!("cannot list the ResourceTemplates: {e}"))?;
        list.items.iter().map(json).collect()
    }

    /// Every `Contract` whose spec is valid, by its object name.
    pub async fn contracts(&self) -> Result<BTreeMap<String, ContractSpec>, String> {
        let api: Api<Contract> = Api::all(self.client.clone());
        let list = api
            .list(&ListParams::default())
            .await
            .map_err(|e| format!("cannot list the Contracts: {e}"))?;
        Ok(list
            .items
            .into_iter()
            .filter_map(|c| Some((c.metadata.name?, c.spec)))
            .collect())
    }

    /// Whether the namespace exists.
    pub async fn has_namespace(&self, name: &str) -> Result<bool, String> {
        let api: Api<Namespace> = Api::all(self.client.clone());
        api.get_opt(name)
            .await
            .map(|n| n.is_some())
            .map_err(|e| format!("cannot read the namespace {name}: {e}"))
    }

    /// The instance as the API server would store it, applied by a
    /// server-side dry run: with the defaults and checked against the
    /// schema and rules of its kind's CRD. An instance that exists is
    /// applied over what it has; a new one gets none of the fields the API
    /// server makes up for it, such as its uid.
    pub async fn dry_run(&self, resource: &ApiResource, instance: &Value) -> Result<Value, String> {
        let namespace = instance["metadata"]["namespace"]
            .as_str()
            .unwrap_or_default();
        let name = instance["metadata"]["name"].as_str().unwrap_or_default();
        let api: Api<DynamicObject> =
            Api::namespaced_with(self.client.clone(), namespace, resource);
        let exists = api
            .get_opt(name)
            .await
            .map_err(|e| format!("cannot read the instance {name}: {e}"))?
            .is_some();
        let params = PatchParams::apply(MANAGER)
            .force()
            .dry_run()
            .validation_strict();
        let applied = api
            .patch(name, &params, &Patch::Apply(instance))
            .await
            .map_err(|e| match e {
                kube::Error::Api(status) => {
                    format!("the API server refuses the instance: {}", status.message)
                }
                other => format!("cannot apply the instance in a dry run: {other}"),
            })?;
        let mut value = json(&applied)?;
        if let Some(metadata) = value["metadata"].as_object_mut() {
            metadata.remove("managedFields");
            if !exists {
                for field in MADE_UP {
                    metadata.remove(field);
                }
            }
        }
        Ok(value)
    }

    /// The object of this `apiVersion`, `kind` and `name` in `namespace`, if
    /// the cluster serves its kind and has it.
    pub async fn get(
        &self,
        api_version: &str,
        kind: &str,
        namespace: &str,
        name: &str,
    ) -> Result<Option<Value>, String> {
        let Some(resource) = self.resource(api_version, kind).await? else {
            return Ok(None);
        };
        let api: Api<DynamicObject> =
            Api::namespaced_with(self.client.clone(), namespace, &resource);
        match api.get_opt(name).await {
            Ok(found) => found.as_ref().map(json).transpose(),
            Err(e) => Err(format!("cannot read the {kind} {name}: {e}")),
        }
    }

    /// The API resource of a kind, if the cluster serves it.
    async fn resource(&self, api_version: &str, kind: &str) -> Result<Option<ApiResource>, String> {
        let key = (api_version.to_owned(), kind.to_owned());
        if let Some(known) = self.kinds.lock().map_err(|e| e.to_string())?.get(&key) {
            return Ok(known.clone());
        }
        let (group, version) = api_version.split_once('/').unwrap_or(("", api_version));
        let gvk = GroupVersionKind::gvk(group, version, kind);
        let found = match discovery::pinned_kind(&self.client, &gvk).await {
            Ok((resource, _)) => Some(resource),
            Err(kube::Error::Discovery(_)) => None,
            Err(kube::Error::Api(status)) if status.is_not_found() => None,
            Err(e) => {
                return Err(format!(
                    "cannot look up the kind {kind} of {api_version}: {e}"
                ));
            }
        };
        self.kinds
            .lock()
            .map_err(|e| e.to_string())?
            .insert(key, found.clone());
        Ok(found)
    }
}

/// An object as JSON.
fn json(object: &DynamicObject) -> Result<Value, String> {
    serde_json::to_value(object).map_err(|e| e.to_string())
}
