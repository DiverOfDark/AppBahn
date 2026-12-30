//! The projects one person may read, from the shared cache, as the top
//! bar's switchers show them: each project with its environments, each a
//! namespace, and the namespaces of the environments it no longer has,
//! which keep running until someone deletes them.

use appbahn_api::GROUP;
use kube::ResourceExt;
use serde::Serialize;
use utoipa::ToSchema;

use crate::access::Action;
use crate::access::Question;
use crate::quotas::Quotas;

/// The projects the person may read, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct Projects {
    pub projects: Vec<Project>,
}

/// A project, as the person sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Project {
    pub name: String,
    /// Its environments, in the order of its spec.
    pub environments: Vec<Environment>,
    /// The namespaces of the environments it no longer has, by namespace.
    pub orphaned: Vec<OrphanedEnvironment>,
}

/// An environment of a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Environment {
    /// Its name, such as `dev`.
    pub name: String,
    /// Its namespace.
    pub namespace: String,
    /// Whether its namespace is in place, as the controller last reported.
    pub ready: bool,
    /// Why it is not ready, when the controller says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The quotas and limits of its namespace, as far as the person may
    /// list them; none when it has none.
    #[serde(skip_serializing_if = "Quotas::is_empty")]
    pub quotas: Quotas,
}

/// The namespace of an environment a project no longer has: it keeps
/// running, and comes back to the project when the environment is added
/// back with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct OrphanedEnvironment {
    /// The environment it was.
    pub name: String,
    pub namespace: String,
    /// Whether the person may delete the namespace.
    pub delete: Action,
}

/// The question that decides whether the person reads every project.
pub fn every_question() -> Question {
    Question::cluster("list", GROUP, "projects")
}

/// The question that decides whether the person reads the project `name`.
pub fn question(name: &str) -> Question {
    Question {
        name: name.to_owned(),
        ..Question::cluster("get", GROUP, "projects")
    }
}

/// The question that decides whether the person may delete the namespace
/// `namespace`: `delete namespaces/<namespace>`.
pub fn delete_question(namespace: &str) -> Question {
    Question::object("delete", "", "namespaces", "", namespace)
}

/// The namespaces a project lists as orphaned.
pub fn orphaned(project: &appbahn_api::Project) -> Vec<String> {
    project
        .status
        .iter()
        .flat_map(|s| &s.orphaned)
        .map(|o| o.namespace.clone())
        .collect()
}

/// The project as the person sees it; `may_delete` says whether they may
/// delete each orphaned namespace.
pub fn project(project: &appbahn_api::Project, may_delete: impl Fn(&str) -> bool) -> Project {
    let status = project.status.clone().unwrap_or_default();
    let environments = project
        .spec
        .environments
        .iter()
        .filter_map(|e| {
            let namespace = e.targets.first()?.namespace.clone();
            let reported = status
                .environments
                .iter()
                .find(|s| s.name == e.name && s.namespace == namespace);
            Some(Environment {
                name: e.name.clone(),
                namespace,
                ready: reported.is_some_and(|s| s.ready),
                message: reported.and_then(|s| s.message.clone()),
                quotas: Quotas::default(),
            })
        })
        .collect::<Vec<_>>();
    let mut orphaned: Vec<OrphanedEnvironment> = status
        .orphaned
        .iter()
        // A namespace the project names again is re-attached, whatever an
        // older status still says.
        .filter(|o| !environments.iter().any(|e| e.namespace == o.namespace))
        .map(|o| OrphanedEnvironment {
            name: o.environment.clone(),
            namespace: o.namespace.clone(),
            delete: Action {
                allowed: may_delete(&o.namespace),
                permission: delete_question(&o.namespace).permission(),
            },
        })
        .collect();
    orphaned.sort_by(|a, b| a.namespace.cmp(&b.namespace));
    Project {
        name: project.name_any(),
        environments,
        orphaned,
    }
}

/// The project that lists `namespace` as orphaned, with that environment.
pub fn orphan<'a>(
    projects: &'a Projects,
    namespace: &str,
) -> Option<(&'a Project, &'a OrphanedEnvironment)> {
    projects.projects.iter().find_map(|p| {
        p.orphaned
            .iter()
            .find(|o| o.namespace == namespace)
            .map(|o| (p, o))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shop() -> appbahn_api::Project {
        serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1", "kind": "Project",
            "metadata": {"name": "shop"},
            "spec": {"environments": [
                {"name": "prod", "targets": [{"namespace": "shop-prod"}]},
                {"name": "dev", "targets": [{"namespace": "shop-dev"}]},
                {"name": "qa", "targets": [{"namespace": "shop-qa"}]},
            ]},
            "status": {
                "environments": [
                    {"name": "prod", "namespace": "shop-prod", "ready": true},
                    {"name": "dev", "namespace": "shop-dev", "ready": false,
                     "message": "the namespace is held by the project other"},
                ],
                "orphaned": [
                    {"namespace": "shop-staging", "environment": "staging"},
                    {"namespace": "shop-qa", "environment": "qa"},
                    {"namespace": "shop-demo", "environment": "demo"},
                ],
            },
        }))
        .expect("a project")
    }

    #[test]
    fn a_project_lists_its_environments_in_order_and_what_it_orphaned() {
        let seen = project(&shop(), |ns| ns == "shop-demo");
        let environments: Vec<(&str, &str, bool)> = seen
            .environments
            .iter()
            .map(|e| (e.name.as_str(), e.namespace.as_str(), e.ready))
            .collect();
        assert_eq!(
            environments,
            [
                ("prod", "shop-prod", true),
                ("dev", "shop-dev", false),
                // Not reported yet: not ready.
                ("qa", "shop-qa", false),
            ]
        );
        assert_eq!(
            seen.environments[1].message.as_deref(),
            Some("the namespace is held by the project other")
        );
        // shop-qa is an environment again; the others, by namespace.
        assert_eq!(
            seen.orphaned,
            [
                OrphanedEnvironment {
                    name: "demo".into(),
                    namespace: "shop-demo".into(),
                    delete: Action {
                        allowed: true,
                        permission: "delete namespaces/shop-demo".into(),
                    },
                },
                OrphanedEnvironment {
                    name: "staging".into(),
                    namespace: "shop-staging".into(),
                    delete: Action {
                        allowed: false,
                        permission: "delete namespaces/shop-staging".into(),
                    },
                },
            ]
        );
        let all = Projects {
            projects: vec![seen],
        };
        let (of, environment) = orphan(&all, "shop-staging").expect("an orphan");
        assert_eq!(
            (of.name.as_str(), environment.name.as_str()),
            ("shop", "staging")
        );
        assert!(orphan(&all, "shop-prod").is_none());
        assert_eq!(
            question("shop").permission(),
            "get projects.appbahn.cloud/shop"
        );
        assert_eq!(every_question().permission(), "list projects.appbahn.cloud");
    }
}
