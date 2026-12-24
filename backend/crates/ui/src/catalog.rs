//! The catalog: the cluster's templates with whether each was accepted and
//! whether the operator CRDs it requires are installed, and the generated
//! kinds whose template is gone, as one person may see them.

use appbahn_api::{ACCEPTED, Category, GROUP, Icon, REQUIREMENTS_MET, ResourceTemplate};
use kube::ResourceExt;
use serde::Serialize;
use utoipa::ToSchema;

use crate::access::Question;
use crate::cache::Orphan;

/// What the catalog screen shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub templates: Vec<Entry>,
    /// The generated kinds no template generates any more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub orphans: Vec<Orphan>,
    /// The permission the person lacks, when they may not see templates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denied: Option<Denied>,
}

/// A missing permission, named.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Denied {
    /// Such as `list resourcetemplates.appbahn.cloud`.
    pub permission: String,
    /// The authorizer's reason or the review's error, when there is one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

/// One template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = CatalogEntry)]
pub struct Entry {
    pub name: String,
    pub kind: String,
    /// Its name as people read it, from its UI hints.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What an instance is, in one sentence, from its UI hints.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The icon its instances show, from its UI hints.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    /// What its instances are to the people who use them, from its UI
    /// hints.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    /// The generated kind's group.
    pub group: String,
    /// The generated kind's CRD name, `<plural>.<group>`.
    pub crd: String,
    /// How many instances of it the person may list.
    pub instances: usize,
    pub template_version: String,
    pub status: Status,
    /// The reason of the `Accepted` condition, such as `Conflict`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// Whether the CRDs the template requires are installed.
    pub requirements: Requirements,
    /// The message of the `RequirementsMet` condition, naming the missing
    /// CRDs.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub requirements_message: String,
    /// The CRDs the template requires, such as
    /// `Cluster (postgresql.cnpg.io/v1)`.
    #[serde(rename = "requiredCRDs", skip_serializing_if = "Vec::is_empty")]
    pub required_crds: Vec<String>,
    /// How to install the operators the template requires.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub install_hint: String,
    /// The contracts the template provides, such as `s3/v1`: templates that
    /// provide one contract are its flavours.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<String>,
}

/// Whether the controller found every CRD the template requires installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum Requirements {
    Met,
    Missing,
    /// The controller has not yet checked this generation.
    Unknown,
}

/// Whether the controller accepted the template's current generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = TemplateStatus)]
pub enum Status {
    Accepted,
    Rejected,
    /// The controller has not yet checked this generation.
    Pending,
}

/// The question that decides whether a person sees the catalog.
pub fn question() -> Question {
    Question::cluster("list", GROUP, "resourcetemplates")
}

/// The review that decides whether the person manages the platform's
/// templates, and so sees its pages.
pub fn manage_question() -> Question {
    Question::cluster("create", GROUP, "resourcetemplates")
}

/// The catalog of these templates and orphaned kinds.
pub fn allowed<'a>(
    templates: impl IntoIterator<Item = &'a ResourceTemplate>,
    orphans: Vec<Orphan>,
) -> Catalog {
    Catalog {
        templates: templates.into_iter().map(entry).collect(),
        orphans,
        denied: None,
    }
}

/// The empty catalog of a person who may not list templates.
pub fn denied(reason: String) -> Catalog {
    Catalog {
        templates: Vec::new(),
        orphans: Vec::new(),
        denied: Some(Denied {
            permission: question().permission(),
            reason,
        }),
    }
}

fn entry(template: &ResourceTemplate) -> Entry {
    let current = |type_: &str| {
        template.status.as_ref().and_then(|s| {
            s.conditions
                .iter()
                .find(|c| c.type_ == type_ && c.observed_generation >= template.metadata.generation)
        })
    };
    let condition = current(ACCEPTED);
    let met = current(REQUIREMENTS_MET);
    let status = match condition.map(|c| c.status.as_str()) {
        Some("True") => Status::Accepted,
        Some("False") => Status::Rejected,
        _ => Status::Pending,
    };
    let ui = template.spec.ui.as_ref();
    Entry {
        name: template.name_any(),
        kind: template.spec.crd.kind.clone(),
        title: ui.and_then(|u| u.title.clone()),
        description: ui.and_then(|u| u.description.clone()),
        icon: ui.and_then(|u| u.icon),
        category: ui.and_then(|u| u.category),
        group: template.spec.crd.group.clone(),
        crd: format!("{}.{}", template.spec.crd.plural, template.spec.crd.group),
        instances: 0,
        template_version: template.spec.template_version.clone(),
        status,
        reason: condition.map(|c| c.reason.clone()).unwrap_or_default(),
        message: condition.map(|c| c.message.clone()).unwrap_or_default(),
        requirements: match met.map(|c| c.status.as_str()) {
            Some("True") => Requirements::Met,
            Some("False") => Requirements::Missing,
            _ => Requirements::Unknown,
        },
        requirements_message: met
            .filter(|c| c.status == "False")
            .map(|c| c.message.clone())
            .unwrap_or_default(),
        required_crds: template
            .spec
            .required_crds
            .iter()
            .map(ToString::to_string)
            .collect(),
        install_hint: template.spec.install_hint.clone().unwrap_or_default(),
        provides: template.spec.provides.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn template(generation: i64, condition: serde_json::Value) -> ResourceTemplate {
        serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1",
            "kind": "ResourceTemplate",
            "metadata": {"name": "postgres", "generation": generation},
            "spec": {
                "crd": {"group": "templates.appbahn.cloud", "kind": "Postgres", "plural": "postgres", "version": "v1"},
                "templateVersion": "1.2.0",
            },
            "status": {"conditions": [condition]},
        }))
        .expect("a template")
    }

    fn condition(status: &str, generation: i64) -> serde_json::Value {
        json!({
            "type": "Accepted", "status": status, "reason": "Accepted",
            "message": "generated the CRD postgres.templates.appbahn.cloud",
            "lastTransitionTime": "2026-12-06T00:00:00Z", "observedGeneration": generation,
        })
    }

    #[test]
    fn an_entry_shows_kind_version_and_accepted_with_its_message() {
        let catalog = allowed([&template(2, condition("True", 2))], Vec::new());
        let entry = &catalog.templates[0];
        assert_eq!(
            (entry.name.as_str(), entry.kind.as_str()),
            ("postgres", "Postgres")
        );
        assert_eq!(entry.template_version, "1.2.0");
        assert_eq!(entry.status, Status::Accepted);
        assert_eq!(
            entry.message,
            "generated the CRD postgres.templates.appbahn.cloud"
        );
        assert_eq!(
            allowed([&template(2, condition("False", 2))], Vec::new()).templates[0].status,
            Status::Rejected
        );
    }

    #[test]
    fn a_generation_not_yet_checked_is_pending() {
        let entry = &allowed([&template(3, condition("True", 2))], Vec::new()).templates[0];
        assert_eq!(entry.status, Status::Pending);
        assert_eq!(entry.message, "");
    }

    #[test]
    fn an_entry_shows_missing_required_crds_with_the_install_hint() {
        let mut t = template(2, condition("True", 2));
        t.spec.required_crds = vec![appbahn_api::RequiredCrd {
            api_version: "postgresql.cnpg.io/v1".into(),
            kind: "Cluster".into(),
        }];
        t.spec.install_hint = Some("helm install cnpg cnpg/cloudnative-pg".into());
        let unknown = &allowed([&t], Vec::new()).templates[0];
        assert_eq!(unknown.requirements, Requirements::Unknown);

        let missing =
            "the CRD of Cluster (postgresql.cnpg.io/v1) is not installed; install its operator";
        let status = t.status.as_mut().expect("a status");
        status.conditions.push(
            serde_json::from_value(json!({
                "type": "RequirementsMet", "status": "False", "reason": "MissingRequirement",
                "message": missing, "lastTransitionTime": "2026-12-06T00:00:00Z", "observedGeneration": 2,
            }))
            .expect("a condition"),
        );
        let orphan = Orphan {
            crd_name: "caches.templates.appbahn.cloud".into(),
            kind: "Cache".into(),
            group: "templates.appbahn.cloud".into(),
            template: "cache".into(),
            instances: 3,
        };
        let catalog = allowed([&t], vec![orphan]);
        let json = serde_json::to_value(&catalog).expect("json");
        assert_eq!(json["templates"][0]["requirements"], "missing");
        assert_eq!(json["templates"][0]["requirementsMessage"], missing);
        assert_eq!(
            json["templates"][0]["requiredCRDs"],
            json!(["Cluster (postgresql.cnpg.io/v1)"])
        );
        assert_eq!(
            json["templates"][0]["installHint"],
            "helm install cnpg cnpg/cloudnative-pg"
        );
        assert_eq!(
            json["orphans"],
            json!([{
                "crdName": "caches.templates.appbahn.cloud", "kind": "Cache",
                "group": "templates.appbahn.cloud", "template": "cache", "instances": 3,
            }])
        );
    }

    #[test]
    fn an_entry_names_the_contracts_its_template_provides() {
        let mut t = template(2, condition("True", 2));
        let json = serde_json::to_value(allowed([&t], Vec::new())).expect("json");
        assert!(json["templates"][0].get("provides").is_none(), "{json}");
        t.spec.provides = vec!["s3/v1".into()];
        let json = serde_json::to_value(allowed([&t], Vec::new())).expect("json");
        assert_eq!(json["templates"][0]["provides"], json!(["s3/v1"]));
    }

    #[test]
    fn a_denied_catalog_names_the_permission() {
        let catalog = denied(String::new());
        assert!(catalog.templates.is_empty());
        let json = serde_json::to_value(&catalog).expect("json");
        assert_eq!(
            json["denied"],
            json!({"permission": "list resourcetemplates.appbahn.cloud"})
        );
    }

    #[test]
    fn an_entry_carries_the_title_description_icon_and_category_of_its_hints() {
        let mut hinted = template(1, condition("True", 1));
        hinted.spec.ui = Some(
            serde_json::from_value(json!({
                "title": "Postgres",
                "description": "PostgreSQL with backups",
                "icon": "database",
                "category": "data",
            }))
            .expect("hints"),
        );
        let plain = template(1, condition("True", 1));
        let catalog = allowed([&hinted, &plain], Vec::new());
        let entry = json!(catalog.templates[0]);
        assert_eq!(entry["title"], "Postgres");
        assert_eq!(entry["description"], "PostgreSQL with backups");
        assert_eq!(entry["icon"], "database");
        assert_eq!(entry["category"], "data");
        let entry = json!(catalog.templates[1]);
        for field in ["title", "description", "icon", "category"] {
            assert!(entry.get(field).is_none(), "{field} without hints");
        }
    }

    #[test]
    fn the_template_crd_admits_only_the_sets_icons_and_categories() {
        use kube::CustomResourceExt;
        let crd = json!(ResourceTemplate::crd());
        let ui = &crd["spec"]["versions"][0]["schema"]["openAPIV3Schema"]["properties"]["spec"]["properties"]
            ["ui"]["properties"];
        let values = |field: &str| -> Vec<String> {
            let schema = &ui[field];
            let found = schema["enum"]
                .as_array()
                .or_else(|| schema["anyOf"][0]["enum"].as_array())
                .or_else(|| schema["oneOf"][0]["enum"].as_array())
                .unwrap_or_else(|| panic!("{field} is an enum: {schema}"));
            let mut values: Vec<String> = found
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            values.sort();
            values
        };
        assert_eq!(
            values("icon"),
            [
                "app", "bucket", "cache", "cron", "database", "generic", "queue", "secret",
                "stream", "volume"
            ]
        );
        assert_eq!(values("category"), ["app", "config", "data", "messaging"]);
    }
}
