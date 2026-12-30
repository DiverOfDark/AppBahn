//! What a person may see: the catalog, the projects, a namespace's
//! instances and an instance's panel, worked out from the cache and the
//! access reviews, for the routes and the websocket alike.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use appbahn_api::ResourceTemplate;
use kube::ResourceExt;
use kube::api::DynamicObject;

use crate::access::Action;
use crate::access::Reviewer;
use crate::catalog::{self, Catalog};
use crate::changes;
use crate::diff::{self, EnvironmentDiff};
use crate::instances;
use crate::layout;
use crate::namespace::Instances;
use crate::panel::{self, Panel};
use crate::projects::{self, Projects};
use crate::quotas;
use crate::search::{self, Search};
use crate::session::User;

use super::App;

impl<R: Reviewer> App<R> {
    /// The catalog as the person may see it: every template when the
    /// cluster lets them list templates, else none, with the permission
    /// they lack. Each template counts only the instances the person may
    /// list; an orphaned kind counts all of its instances, since no one may
    /// list them once its template, and with it its roles, is gone. The
    /// counts are asked for alongside the catalog, and dropped when it is
    /// refused.
    pub(super) async fn catalog(&self, user: &User) -> Catalog {
        let _ = tokio::time::timeout(Duration::from_secs(10), self.cache.ready()).await;
        let mut catalog = catalog::allowed(
            self.cache.templates().iter().map(AsRef::as_ref),
            self.cache.orphans(),
        );
        let question = catalog::question();
        let (answer, counts) = tokio::join!(
            self.reviews.check(user, &question),
            futures::future::join_all(
                catalog
                    .templates
                    .iter()
                    .map(|entry| self.listed(user, &entry.crd)),
            ),
        );
        match answer {
            Ok(answer) if answer.allowed => {
                for (entry, count) in catalog.templates.iter_mut().zip(counts) {
                    entry.instances = count;
                }
                catalog
            }
            Ok(answer) => catalog::denied(answer.reason),
            Err(e) => {
                tracing::warn!(error = %e, user = %user.username, "an access review failed");
                catalog::denied(e)
            }
        }
    }

    /// Whether the cluster lets the person do what `question` asks; a
    /// review that fails says no.
    pub(super) async fn allowed(&self, user: &User, question: &crate::access::Question) -> bool {
        match self.reviews.check(user, question).await {
            Ok(answer) => answer.allowed,
            Err(e) => {
                tracing::warn!(error = %e, user = %user.username, "an access review failed");
                false
            }
        }
    }

    /// Where the person may list the kind generated as `crd`: everywhere
    /// when the cluster says so, else the namespaces among those holding
    /// `objects` where it lets them.
    async fn listable(
        &self,
        user: &User,
        crd: &str,
        objects: &[Arc<DynamicObject>],
    ) -> (bool, BTreeSet<String>) {
        if self.allowed(user, &search::everywhere(crd)).await {
            return (true, BTreeSet::new());
        }
        let candidates: Vec<String> = search::namespaces(objects).into_iter().collect();
        let questions: Vec<_> = candidates
            .iter()
            .map(|ns| instances::question(crd, ns))
            .collect();
        let answers =
            futures::future::join_all(questions.iter().map(|q| self.allowed(user, q))).await;
        let namespaces = candidates
            .into_iter()
            .zip(answers)
            .filter_map(|(ns, allowed)| allowed.then_some(ns))
            .collect();
        (false, namespaces)
    }

    /// How many instances of the kind generated as `crd` the person may
    /// list.
    pub(super) async fn listed(&self, user: &User, crd: &str) -> usize {
        let objects = self.cache.instances(crd);
        let (everywhere, namespaces) = self.listable(user, crd, &objects).await;
        objects
            .iter()
            .filter_map(|o| o.namespace())
            .filter(|ns| everywhere || namespaces.contains(ns))
            .count()
    }

    /// What the command palette may find for the person: the templates
    /// when they may list them, and the instances of each kind in each
    /// namespace where they may list it, asked cluster-wide first and, when
    /// that is refused, per namespace that holds instances of the kind.
    pub(super) async fn search(&self, user: &User) -> Search {
        let _ = tokio::time::timeout(Duration::from_secs(10), self.cache.ready()).await;
        let templates = self.cache.templates();
        let (found, templates_denied) = if self.allowed(user, &catalog::question()).await {
            (search::templates(templates.iter().map(AsRef::as_ref)), None)
        } else {
            (Vec::new(), Some(catalog::question().permission()))
        };
        let kinds: Vec<(String, Vec<Arc<DynamicObject>>)> = self
            .cache
            .kinds()
            .into_iter()
            .map(|crd| {
                let objects = self.cache.instances(&crd);
                (crd, objects)
            })
            .filter(|(_, objects)| !objects.is_empty())
            .collect();
        let listable = futures::future::join_all(
            kinds
                .iter()
                .map(|(crd, objects)| self.listable(user, crd, objects)),
        )
        .await;
        let mut list = Vec::new();
        for ((crd, objects), (everywhere, namespaces)) in kinds.iter().zip(listable) {
            let template = template_of(&templates, crd);
            list.extend(search::instances(
                crd,
                template,
                objects,
                everywhere,
                &namespaces,
            ));
        }
        search::sort(&mut list);
        Search {
            templates: found,
            templates_denied,
            instances: list,
        }
    }

    /// The projects the person may read: every one when they may list
    /// projects, else each they may get by name; each orphaned namespace
    /// with whether they may delete it. Whether they may read a project
    /// and delete its orphaned namespaces is asked at once, for every
    /// project at once.
    pub(super) async fn projects(&self, user: &User) -> Projects {
        let every = self.allowed(user, &projects::every_question()).await;
        let seen = self.cache.projects();
        let list = futures::future::join_all(seen.iter().map(|project| async move {
            let orphaned = projects::orphaned(project);
            let questions: Vec<_> = orphaned
                .iter()
                .map(|ns| projects::delete_question(ns))
                .collect();
            // Asked with the rest, so the projects wait for one round.
            let quota_questions: Vec<_> = project
                .spec
                .environments
                .iter()
                .filter_map(|e| e.targets.first())
                .flat_map(|t| {
                    [
                        quotas::quota_question(&t.namespace),
                        quotas::limits_question(&t.namespace),
                    ]
                })
                .collect();
            let (readable, answers, quota_answers) = tokio::join!(
                async {
                    every
                        || self
                            .allowed(user, &projects::question(&project.name_any()))
                            .await
                },
                futures::future::join_all(questions.iter().map(|q| self.allowed(user, q))),
                futures::future::join_all(quota_questions.iter().map(|q| self.allowed(user, q))),
            );
            if !readable {
                return None;
            }
            let deletable: BTreeSet<String> = orphaned
                .into_iter()
                .zip(answers)
                .filter_map(|(ns, allowed)| allowed.then_some(ns))
                .collect();
            let granted: BTreeSet<String> = quota_questions
                .iter()
                .zip(quota_answers)
                .filter(|(_, allowed)| *allowed)
                .map(|(q, _)| q.permission())
                .collect();
            let mut seen = projects::project(project, |ns| deletable.contains(ns));
            self.fill_quotas(&mut seen, &granted);
            Some(seen)
        }))
        .await;
        Projects {
            projects: list.into_iter().flatten().collect(),
        }
    }

    /// Gives each environment of `project` the quotas and limits of its
    /// namespace the person may list: those whose permission is `granted`.
    fn fill_quotas(&self, project: &mut projects::Project, granted: &BTreeSet<String>) {
        let (all_quotas, all_limits) = (self.cache.quotas(), self.cache.limit_ranges());
        for environment in &mut project.environments {
            let namespace = environment.namespace.clone();
            let (quota_question, limits_question) = (
                quotas::quota_question(&namespace),
                quotas::limits_question(&namespace),
            );
            let mut seen = quotas::Quotas::default();
            if granted.contains(&quota_question.permission()) {
                seen.quotas = quotas::quotas(&namespace, &all_quotas);
            } else {
                seen.denied.push(quota_question.permission());
            }
            if granted.contains(&limits_question.permission()) {
                seen.limits = quotas::limits(&namespace, &all_limits);
            } else {
                seen.denied.push(limits_question.permission());
            }
            environment.quotas = seen;
        }
    }

    /// How the environment of `namespace` differs from the one of `with`,
    /// or, without it, from the next of its project, as the person may see
    /// them; none when no project the person may read has both.
    pub(super) async fn diff(
        &self,
        user: &User,
        namespace: &str,
        with: Option<&str>,
    ) -> Option<EnvironmentDiff> {
        let _ = tokio::time::timeout(Duration::from_secs(10), self.cache.ready()).await;
        let every = self.allowed(user, &projects::every_question()).await;
        let mut found = None;
        for project in self.cache.projects() {
            let seen = projects::project(&project, |_| false);
            let namespaces: Vec<String> = seen
                .environments
                .iter()
                .map(|e| e.namespace.clone())
                .collect();
            if !namespaces.iter().any(|n| n == namespace) {
                continue;
            }
            let other = match with {
                Some(w) => Some(w.to_owned()),
                None => diff::next(&namespaces, namespace),
            };
            let Some(other) = other.filter(|o| o != namespace && namespaces.contains(o)) else {
                continue;
            };
            if !every && !self.allowed(user, &projects::question(&seen.name)).await {
                continue;
            }
            found = Some((seen, other));
            break;
        }
        let (project, other) = found?;
        let environment = |ns: &str| {
            project
                .environments
                .iter()
                .find(|e| e.namespace == ns)
                .map(|e| e.name.clone())
                .unwrap_or_default()
        };
        let (from_env, to_env) = (environment(namespace), environment(&other));
        let from = self.side(user, &from_env, namespace).await;
        let to = self.side(user, &to_env, &other).await;
        let templates = self.cache.templates();
        Some(diff::diff(&project.name, &from, &to, |crd| {
            template_of(&templates, crd)
        }))
    }

    /// The environment `environment`, the namespace `namespace`, as the
    /// person may see it: the instances of each kind they may list there.
    async fn side<'a>(
        &self,
        user: &User,
        environment: &'a str,
        namespace: &'a str,
    ) -> diff::Side<'a> {
        let crds = self.cache.kinds();
        let questions: Vec<_> = crds
            .iter()
            .map(|crd| instances::question(crd, namespace))
            .collect();
        let answers =
            futures::future::join_all(questions.iter().map(|q| self.allowed(user, q))).await;
        let mut side = diff::Side {
            environment,
            namespace,
            listed: std::collections::BTreeMap::new(),
            denied: std::collections::BTreeMap::new(),
        };
        for ((crd, question), allowed) in crds.iter().zip(&questions).zip(answers) {
            if allowed {
                let here = self
                    .cache
                    .instances(crd)
                    .into_iter()
                    .filter(|o| o.namespace().as_deref() == Some(namespace))
                    .collect();
                side.listed.insert(crd.clone(), here);
            } else {
                side.denied.insert(crd.clone(), question.permission());
            }
        }
        side
    }

    /// A namespace's instances as the person may see them: those of every
    /// kind they may list there, with the resources each uses that they may
    /// read, the grants and claims on each and the workloads each rendered,
    /// as far as they may list them. The questions are asked in two rounds,
    /// each all at once: those the namespace's objects decide, then those of
    /// the instances the person sees.
    pub(super) async fn instances(&self, user: &User, namespace: &str) -> Instances {
        self.instances_in(user, namespace, Scope::All).await
    }

    /// A namespace's own instances as the person may see them, asking only
    /// about them: what the canvas draws first, while the answers about
    /// other kinds and namespaces are still awaited. Those it does not ask
    /// count as refused: it lists no kind without an instance there, names
    /// no namespace, and shows no resource of another namespace as
    /// readable. None when the person sees no instance there.
    pub(super) async fn own_instances(&self, user: &User, namespace: &str) -> Option<Instances> {
        Some(self.instances_in(user, namespace, Scope::Own).await)
            .filter(|seen| !seen.instances.is_empty())
    }

    async fn instances_in(&self, user: &User, namespace: &str, scope: Scope) -> Instances {
        let _ = tokio::time::timeout(Duration::from_secs(10), self.cache.ready()).await;
        use instances::Related;
        let crds = self.cache.kinds();
        let templates = self.cache.templates();
        let mut every: Vec<instances::Kind> = self.kinds(&crds, &templates).collect();
        if scope == Scope::Own {
            every.retain(|kind| {
                kind.instances
                    .iter()
                    .any(|i| i.namespace().as_deref() == Some(namespace))
            });
        }
        // One view of the namespace's objects both picks the questions and
        // builds the list, so an object that arrives while they are answered
        // cannot show unasked. The workloads of every kind's instances are
        // asked about with the kinds, so as not to wait for them; only those
        // of the kinds the person may list show.
        let tree = crate::workloads::Tree::new(self.cache.nodes(namespace));
        let saved = self.cache.layout(namespace);
        let listing: Vec<_> = every
            .iter()
            .map(|kind| instances::question(kind.crd, namespace))
            .collect();
        let workload_questions = instances::workload_questions(
            namespace,
            &every,
            &tree,
            self.cache.certificates_served(),
        );
        let read_layout = layout::read_question(namespace);
        let save_layout = layout::save_question(namespace, saved.is_some());
        let all = instances::namespaces_question();
        let (listed, all_namespaces, workload_answers, may_read_layout, may_save_layout) = tokio::join!(
            futures::future::join_all(listing.iter().map(|q| self.allowed(user, q))),
            async {
                match scope {
                    Scope::All => self.allowed(user, &all).await,
                    Scope::Own => false,
                }
            },
            futures::future::join_all(workload_questions.iter().map(|q| self.allowed(user, q))),
            self.allowed(user, &read_layout),
            self.allowed(user, &save_layout),
        );
        let mut kinds = Vec::new();
        let mut denied = Vec::new();
        for ((kind, question), allowed) in every.into_iter().zip(&listing).zip(listed) {
            if allowed {
                kinds.push(kind);
            } else {
                denied.push(question.permission());
            }
        }
        let namespaces = if all_namespaces {
            self.cache.namespaces()
        } else {
            Vec::new()
        };
        let answers: std::collections::BTreeMap<String, bool> = workload_questions
            .iter()
            .map(|q| q.permission())
            .zip(workload_answers)
            .collect();
        let shareable = |crd: &str| {
            templates
                .iter()
                .any(|t| t.spec.crd.crd_name() == crd && t.spec.tenancy.is_some())
        };
        let mut list = instances::list(namespace, kinds, &self.cache, &tree, &answers);

        // The second round: what each instance the person sees uses, and
        // what they may do with it.
        let mut questions: Vec<crate::access::Question> = Vec::new();
        let mut ask = |q: crate::access::Question| {
            if !questions.contains(&q) {
                questions.push(q);
            }
        };
        for instance in &list {
            for dependency in &instance.dependencies {
                if let Some(crd) = &dependency.crd {
                    let at = dependency.namespace.as_deref().unwrap_or(namespace);
                    if scope == Scope::All || at == namespace {
                        ask(instances::question(crd, at));
                    }
                }
            }
            if shareable(&instance.crd) {
                ask(instances::sharing_question("resourcegrants", namespace));
                ask(instances::sharing_question("resourceclaims", namespace));
            }
            for verb in ["patch", "delete"] {
                ask(changes::question(verb, &instance.crd, namespace));
            }
            if let Some(secret) = &instance.binding_secret
                && instance.outputs.iter().any(|o| o.secret)
            {
                ask(instances::reveal_question(namespace, secret));
            }
        }
        let answers =
            futures::future::join_all(questions.iter().map(|q| self.allowed(user, q))).await;
        let answers: std::collections::BTreeMap<String, bool> = questions
            .iter()
            .map(|q| q.permission())
            .zip(answers)
            .collect();
        // A question not asked above counts as refused.
        let allowed = |q: &crate::access::Question| answers.get(&q.permission()) == Some(&true);
        for instance in &mut list {
            for dependency in &mut instance.dependencies {
                if let Some(crd) = &dependency.crd {
                    let at = dependency.namespace.as_deref().unwrap_or(namespace);
                    dependency.readable = allowed(&instances::question(crd, at));
                }
            }
            if shareable(&instance.crd) {
                let question = instances::sharing_question("resourcegrants", namespace);
                if !allowed(&question) {
                    instance.grants.clear();
                    instance.grants_denied = Some(question.permission());
                }
                let question = instances::sharing_question("resourceclaims", namespace);
                if !allowed(&question) {
                    instance.claims.clear();
                    instance.claims_denied = Some(question.permission());
                }
            } else {
                // Only an instance whose template has a tenancy can be
                // shared; the others show none, whatever names them.
                instance.grants.clear();
                instance.claims.clear();
            }
            for verb in ["patch", "delete"] {
                let question = changes::question(verb, &instance.crd, namespace);
                let action = Some(Action {
                    allowed: allowed(&question),
                    permission: question.permission(),
                });
                if verb == "patch" {
                    instance.edit = action;
                } else {
                    instance.delete = action;
                }
            }
            let Some(secret) = &instance.binding_secret else {
                continue;
            };
            if !instance.outputs.iter().any(|o| o.secret) {
                continue;
            }
            let question = instances::reveal_question(namespace, secret);
            instance.reveal = Some(instances::Reveal {
                allowed: allowed(&question),
                permission: question.permission(),
            });
        }
        let canvas = crate::canvas::graph(namespace, &list, |i| {
            let category = templates
                .iter()
                .find(|t| t.name_any() == i.template)
                .and_then(|t| t.spec.ui.as_ref())
                .and_then(|ui| ui.category);
            match category {
                Some(category) => category == appbahn_api::Category::App,
                None => !i.dependencies.is_empty(),
            }
        });
        let canvas = crate::canvas::with_templates(canvas, templates.iter().map(AsRef::as_ref));
        // The saved layout of the canvas as the person sees it: the
        // positions of its nodes, when they may read it, and whether they
        // may save theirs.
        let layout = layout::CanvasLayout {
            positions: if may_read_layout {
                layout::positions(saved.as_deref(), &canvas)
            } else {
                std::collections::BTreeMap::new()
            },
            save: Action {
                allowed: may_save_layout,
                permission: save_layout.permission(),
            },
        };
        Instances {
            namespace: namespace.to_owned(),
            namespaces,
            instances: list,
            canvas,
            layout,
            denied,
        }
    }

    /// Each kind of `crds`, with its template among `templates` and its
    /// instances.
    fn kinds<'a>(
        &self,
        crds: &'a [String],
        templates: &'a [Arc<ResourceTemplate>],
    ) -> impl Iterator<Item = instances::Kind<'a>> {
        crds.iter().map(|crd| instances::Kind {
            crd,
            template: template_of(templates, crd),
            instances: self.cache.instances(crd),
        })
    }

    /// The nodes of `namespace`'s whole canvas, of every instance there,
    /// whoever may see them: what a saved position may still be of.
    pub(super) fn live_nodes(&self, namespace: &str) -> BTreeSet<String> {
        let templates = self.cache.templates();
        let crds = self.cache.kinds();
        let kinds = self.kinds(&crds, &templates);
        use instances::Related;
        // No permission is asked, so the list shows no workloads: only its
        // nodes are wanted here.
        let tree = crate::workloads::Tree::new(self.cache.nodes(namespace));
        let list = instances::list(
            namespace,
            kinds,
            &self.cache,
            &tree,
            &std::collections::BTreeMap::new(),
        );
        crate::canvas::graph(namespace, &list, |_| false)
            .nodes
            .into_iter()
            .map(|n| n.id)
            .collect()
    }

    /// The resource panel of the instance `name` of the kind generated as
    /// `crd` in `namespace`, as the person may see it; none when there is no
    /// such instance or they may not list its kind there.
    pub(super) async fn panel(
        &self,
        user: &User,
        namespace: &str,
        crd: &str,
        name: &str,
    ) -> Option<Panel> {
        let _ = tokio::time::timeout(Duration::from_secs(10), self.cache.ready()).await;
        use instances::Related;
        if !self
            .allowed(user, &instances::question(crd, namespace))
            .await
        {
            return None;
        }
        let instance = self.cache.instance(crd, namespace, name)?;
        let objects = appbahn_api::RenderedObject::from_status(&instance.data["status"]);
        // One view of the namespace's objects both picks the questions and
        // builds the tree, so an object that arrives while they are answered
        // cannot show unasked.
        let tree = crate::workloads::Tree::new(self.cache.nodes(namespace));
        let questions = panel::questions(namespace, &objects, &tree, &self.cache);
        let answers =
            futures::future::join_all(questions.iter().map(|q| self.allowed(user, q))).await;
        let answers: std::collections::BTreeMap<String, bool> = questions
            .iter()
            .map(|q| q.permission())
            .zip(answers)
            .collect();
        Some(panel::panel(
            &instance,
            &objects,
            &tree,
            &self.cache,
            &answers,
        ))
    }
}

/// Which questions a namespace's instances are worked out from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Only those about the namespace's own instances.
    Own,
    /// Every one.
    All,
}

/// One part of what the websocket shows a person; see [`App::updates`].
pub(super) enum Part {
    Catalog(Catalog),
    Projects(Projects),
    Instances(Instances),
    /// The namespace's own instances, sent only when no complete list was
    /// sent before; none when the person sees none there.
    OwnInstances(Option<Instances>),
    /// None when there is no such instance, or the person may not see it.
    Panel(Option<Panel>),
    /// None when no project the person may read has both environments.
    Diff(Option<EnvironmentDiff>),
}

impl<R: Reviewer> App<R> {
    /// What the websocket shows the person now, each part as soon as it is
    /// worked out, all of them alongside each other: the catalog and the
    /// projects, with a namespace its instances, with an instance, a kind's
    /// CRD name and a name, its panel, and with `compare` the namespace's
    /// diff with that environment, or with the next of its project. A part
    /// that waits for the cluster's answers holds up no other. The `first`
    /// updates of a connection also hold the namespace's own instances, so
    /// the canvas draws them without waiting for answers about other kinds
    /// and namespaces.
    pub(super) fn updates<'a>(
        &'a self,
        user: &'a User,
        namespace: Option<&'a str>,
        instance: Option<(&'a str, &'a str)>,
        compare: Option<Option<&'a str>>,
        first: bool,
    ) -> futures::stream::FuturesUnordered<futures::future::BoxFuture<'a, Part>> {
        use futures::FutureExt;
        use tracing::Instrument;
        // Each part logs what it waits for under its own name.
        let part = |name: &'static str, future: futures::future::BoxFuture<'a, Part>| {
            future
                .instrument(tracing::debug_span!("part", name))
                .boxed()
        };
        let parts = futures::stream::FuturesUnordered::new();
        parts.push(part(
            "catalog",
            self.catalog(user).map(Part::Catalog).boxed(),
        ));
        parts.push(part(
            "projects",
            self.projects(user).map(Part::Projects).boxed(),
        ));
        if let Some(namespace) = namespace {
            if first {
                parts.push(part(
                    "own instances",
                    self.own_instances(user, namespace)
                        .map(Part::OwnInstances)
                        .boxed(),
                ));
            }
            parts.push(part(
                "instances",
                self.instances(user, namespace).map(Part::Instances).boxed(),
            ));
            if let Some((kind, name)) = instance {
                parts.push(part(
                    "panel",
                    self.panel(user, namespace, kind, name)
                        .map(Part::Panel)
                        .boxed(),
                ));
            }
            if let Some(with) = compare {
                parts.push(part(
                    "diff",
                    self.diff(user, namespace, with).map(Part::Diff).boxed(),
                ));
            }
        }
        parts
    }
}

/// The template among `templates` that generates the kind `crd`.
fn template_of<'a>(
    templates: &'a [Arc<ResourceTemplate>],
    crd: &str,
) -> Option<&'a ResourceTemplate> {
    templates
        .iter()
        .find(|t| t.spec.crd.crd_name() == crd)
        .map(AsRef::as_ref)
}
