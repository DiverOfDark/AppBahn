//! The [`Contract`] kind, and how a template names the contracts it
//! provides or asks for.

use std::collections::BTreeMap;

use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{is_dns_label, is_version};

/// The annotation on a binding Secret naming the contract it was written
/// for, such as `postgresql/v1`.
pub const CONTRACT_ANNOTATION: &str = "appbahn.cloud/contract";

/// A contract: the output keys a template that provides it writes to its
/// binding Secret, and which of them are secret. Cluster-scoped; the
/// contract `postgresql/v1` is the object named `postgresql-v1`.
#[derive(CustomResource, Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[kube(
    group = "appbahn.cloud",
    version = "v1alpha1",
    kind = "Contract",
    printcolumn = r#"{"name": "Keys", "type": "string", "jsonPath": ".spec.keys[*].name"}"#,
    printcolumn = r#"{"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct ContractSpec {
    /// What the contract stands for, in a sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The keys every provider writes.
    pub keys: Vec<ContractKey>,
}

/// One key of a contract.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct ContractKey {
    /// The key, such as `host` or `ca.crt`.
    pub name: String,
    /// Whether its value is secret: it may land only in Secrets, and the
    /// UI masks it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
    /// When a provider must write it: only while each of these other keys
    /// has the value given, such as `{authMode: keys}`; always when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub when: BTreeMap<String, String>,
}

/// A reference to a contract, `<name>/<version>`, such as `postgresql/v1`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContractRef {
    /// Its name, such as `postgresql`: the binding Secret's `type`.
    pub name: String,
    /// Its version, such as `v1`.
    pub version: String,
}

impl ContractRef {
    /// Reads `<name>/<version>`: a name that is a lowercase DNS label, and
    /// a version such as `v1` or `v2beta1`.
    pub fn parse(text: &str) -> Result<ContractRef, String> {
        let bad = || {
            format!(
                "{text:?} is not a contract such as postgresql/v1: a lowercase name, a slash and a version"
            )
        };
        let (name, version) = text.split_once('/').ok_or_else(bad)?;
        if !is_dns_label(name) || name.len() > 50 || !is_version(version) {
            return Err(bad());
        }
        Ok(ContractRef {
            name: name.to_owned(),
            version: version.to_owned(),
        })
    }

    /// The name of the `Contract` object: `<name>-<version>`.
    pub fn object_name(&self) -> String {
        format!("{}-{}", self.name, self.version)
    }
}

impl std::fmt::Display for ContractRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.name, self.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kube::CustomResourceExt;

    #[test]
    fn the_contract_kind_is_cluster_scoped_in_appbahn_cloud() {
        let crd = Contract::crd();
        assert_eq!(
            crd.metadata.name.as_deref(),
            Some("contracts.appbahn.cloud")
        );
        assert_eq!(crd.spec.scope, "Cluster");
        let contract: ContractSpec = serde_json::from_value(serde_json::json!({
            "keys": [{"name": "host"}, {"name": "password", "secret": true}],
        }))
        .expect("a contract");
        assert!(!contract.keys[0].secret);
        assert!(contract.keys[1].secret);
    }

    #[test]
    fn a_contract_key_is_required_always_or_when_other_keys_have_a_value() {
        let contract: ContractSpec = serde_json::from_value(serde_json::json!({
            "keys": [
                {"name": "authMode"},
                {"name": "accessKeyId", "secret": true, "when": {"authMode": "keys"}},
            ],
        }))
        .expect("a contract");
        assert!(contract.keys[0].when.is_empty());
        assert_eq!(contract.keys[1].when["authMode"], "keys");
        let back = serde_json::to_value(&contract).expect("json");
        assert!(back["keys"][0].get("when").is_none(), "{back}");
    }

    #[test]
    fn a_contract_reference_is_a_name_and_a_version() {
        let parsed = ContractRef::parse("kafka-topic/v1").expect("a contract");
        assert_eq!(parsed.name, "kafka-topic");
        assert_eq!(parsed.object_name(), "kafka-topic-v1");
        assert_eq!(parsed.to_string(), "kafka-topic/v1");
        for bad in [
            "postgresql",
            "Postgres/v1",
            "pg/1",
            "pg/v1/x",
            "/v1",
            "pg/v01",
            "-pg/v1",
        ] {
            assert!(ContractRef::parse(bad).is_err(), "{bad}");
        }
    }
}
