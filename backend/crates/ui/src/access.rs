//! What a person may do, from `SubjectAccessReview`s the UI makes for them:
//! one review per person, namespace, resource and verb, its answer reused for
//! about a minute. A review runs through the cluster's whole authorizer chain,
//! webhooks included, so its answer is the cluster's own.
//!
//! A refusal about a resource nobody asked about until a minute ago is
//! reused for two seconds only. A kind a template just generated is asked
//! about the moment it appears, before the cluster has the roles that grant
//! it: kept for the minute, that refusal would hide the kind's instances
//! from a person who may read them.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use k8s_openapi::api::authorization::v1::{
    ResourceAttributes, SubjectAccessReview, SubjectAccessReviewSpec,
};
use kube::api::PostParams;
use kube::{Api, Client};
use serde::Serialize;
use tokio::sync::OnceCell;
use tokio::time::Instant;
use utoipa::ToSchema;

use crate::session::User;

/// How long an answer is reused.
pub const TTL: Duration = Duration::from_secs(60);

/// How long a refusal is reused while its resource is new here: first asked
/// about less than [`TTL`] ago.
const EARLY_REFUSAL: Duration = Duration::from_secs(2);

/// One question: may the person `verb` `resource` in `group`, in
/// `namespace` (empty: cluster-wide), and only the object `name` (empty:
/// any)?
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Question {
    pub verb: String,
    pub group: String,
    pub resource: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub namespace: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
}

impl Question {
    /// A question about every namespace, or a cluster-scoped resource.
    pub fn cluster(verb: &str, group: &str, resource: &str) -> Question {
        Question {
            verb: verb.to_owned(),
            group: group.to_owned(),
            resource: resource.to_owned(),
            namespace: String::new(),
            name: String::new(),
        }
    }

    /// A question about one object in a namespace.
    pub fn object(
        verb: &str,
        group: &str,
        resource: &str,
        namespace: &str,
        name: &str,
    ) -> Question {
        Question {
            namespace: namespace.to_owned(),
            name: name.to_owned(),
            ..Question::cluster(verb, group, resource)
        }
    }

    /// The permission as people write it: `list resourcetemplates.appbahn.cloud`,
    /// `get secrets/shop-db in shop`.
    pub fn permission(&self) -> String {
        let mut resource = if self.group.is_empty() {
            self.resource.clone()
        } else {
            format!("{}.{}", self.resource, self.group)
        };
        if !self.name.is_empty() {
            resource = format!("{resource}/{}", self.name);
        }
        if self.namespace.is_empty() {
            format!("{} {resource}", self.verb)
        } else {
            format!("{} {resource} in {}", self.verb, self.namespace)
        }
    }
}

/// The cluster's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub allowed: bool,
    /// The authorizer's reason, often empty.
    pub reason: String,
}

/// Something that answers questions about a person; the cluster, or a test's
/// stand-in.
pub trait Reviewer: Send + Sync {
    fn review(
        &self,
        user: &User,
        question: &Question,
    ) -> impl Future<Output = Result<Answer, String>> + Send;
}

/// Reviews by `SubjectAccessReview`, made with the UI's own credentials.
pub struct ClusterReviewer(pub Client);

impl Reviewer for ClusterReviewer {
    async fn review(&self, user: &User, question: &Question) -> Result<Answer, String> {
        let review = SubjectAccessReview {
            spec: SubjectAccessReviewSpec {
                user: Some(user.username.clone()),
                uid: user.uid.clone(),
                groups: Some(user.groups.clone()),
                extra: (!user.extra.is_empty()).then(|| user.extra.clone().into_iter().collect()),
                resource_attributes: Some(ResourceAttributes {
                    verb: Some(question.verb.clone()),
                    group: Some(question.group.clone()),
                    resource: Some(question.resource.clone()),
                    namespace: (!question.namespace.is_empty()).then(|| question.namespace.clone()),
                    name: (!question.name.is_empty()).then(|| question.name.clone()),
                    ..ResourceAttributes::default()
                }),
                ..SubjectAccessReviewSpec::default()
            },
            ..SubjectAccessReview::default()
        };
        let asked = Instant::now();
        let reviewed = Api::<SubjectAccessReview>::all(self.0.clone())
            .create(&PostParams::default(), &review)
            .await
            .map_err(|e| format!("cannot review access: {e}"))?;
        tracing::debug!(
            took = ?asked.elapsed(),
            user = %user.username,
            permission = %question.permission(),
            "reviewed access",
        );
        let status = reviewed.status.unwrap_or_default();
        Ok(Answer {
            allowed: status.allowed && !status.denied.unwrap_or(false),
            reason: status.reason.unwrap_or_default(),
        })
    }
}

struct Entry {
    made: Instant,
    answer: OnceCell<Answer>,
}

impl Entry {
    /// Whether the answer is still reused at `now`, for a resource first
    /// asked about at `known`. An answer still being asked for is.
    fn fresh(&self, now: Instant, known: Instant) -> bool {
        let age = now.duration_since(self.made);
        let early_refusal =
            self.answer.get().is_some_and(|a| !a.allowed) && self.made.duration_since(known) < TTL;
        age < if early_refusal { EARLY_REFUSAL } else { TTL }
    }
}

type Key = (User, Question);

/// The answers kept, and when each resource, by group and name, was first
/// asked about.
#[derive(Default)]
struct Kept {
    entries: HashMap<Key, Arc<Entry>>,
    known: HashMap<(String, String), Instant>,
}

/// The answers of the last minute, shared by every request and connection of
/// a person.
pub struct Reviews<R> {
    reviewer: R,
    kept: Mutex<Kept>,
}

impl<R: Reviewer> Reviews<R> {
    pub fn new(reviewer: R) -> Reviews<R> {
        Reviews {
            reviewer,
            kept: Mutex::new(Kept::default()),
        }
    }

    /// The answer to the question for the person: reused while it is younger
    /// than the TTL, or than two seconds for a refusal about a resource new
    /// here, and asked once however many requests wait for it.
    pub async fn check(&self, user: &User, question: &Question) -> Result<Answer, String> {
        let entry = {
            let mut kept = self.kept.lock().expect("the reviews lock");
            let Kept { entries, known } = &mut *kept;
            let now = Instant::now();
            let resource = (question.group.clone(), question.resource.clone());
            let known = *known.entry(resource).or_insert(now);
            let key = (user.clone(), question.clone());
            match entries.get(&key) {
                Some(e) if e.fresh(now, known) => e.clone(),
                _ => {
                    entries.retain(|_, e| now.duration_since(e.made) < TTL);
                    let fresh = Arc::new(Entry {
                        made: now,
                        answer: OnceCell::new(),
                    });
                    entries.insert(key, fresh.clone());
                    fresh
                }
            }
        };
        // A failed review is not kept: the next request asks again.
        entry
            .answer
            .get_or_try_init(|| self.reviewer.review(user, question))
            .await
            .cloned()
    }
}

/// An action, with whether the person may take it, and the permission it
/// takes, named when they may not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Action {
    pub allowed: bool,
    /// Such as `create postgres.templates.appbahn.cloud in shop`.
    pub permission: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Counting {
        asked: AtomicUsize,
        /// Whom it allows besides alice.
        also: Mutex<Option<&'static str>>,
    }

    impl Reviewer for Arc<Counting> {
        async fn review(&self, user: &User, _: &Question) -> Result<Answer, String> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
            Ok(Answer {
                allowed: user.username == "alice"
                    || *self.also.lock().expect("the lock") == Some(user.username.as_str()),
                reason: String::new(),
            })
        }
    }

    fn user(name: &str) -> User {
        User {
            username: name.into(),
            ..User::default()
        }
    }

    fn list_templates() -> Question {
        Question::cluster("list", "appbahn.cloud", "resourcetemplates")
    }

    #[tokio::test(start_paused = true)]
    async fn one_review_per_person_and_question_a_minute() {
        let counting = Arc::new(Counting::default());
        let reviews = Reviews::new(counting.clone());
        let alice = user("alice");

        let question = list_templates();
        let loads = (0..20).map(|_| reviews.check(&alice, &question));
        let answers = futures::future::join_all(loads).await;
        assert!(answers.iter().all(|a| a.as_ref().is_ok_and(|a| a.allowed)));
        assert_eq!(counting.asked.load(Ordering::SeqCst), 1);

        tokio::time::advance(Duration::from_secs(30)).await;
        reviews
            .check(&alice, &list_templates())
            .await
            .expect("an answer");
        assert_eq!(counting.asked.load(Ordering::SeqCst), 1);

        let bob = reviews.check(&user("bob"), &list_templates()).await;
        assert!(!bob.expect("an answer").allowed);
        let watch = Question::cluster("watch", "appbahn.cloud", "resourcetemplates");
        reviews.check(&alice, &watch).await.expect("an answer");
        assert_eq!(counting.asked.load(Ordering::SeqCst), 3);

        tokio::time::advance(Duration::from_secs(31)).await;
        reviews
            .check(&alice, &list_templates())
            .await
            .expect("an answer");
        assert_eq!(counting.asked.load(Ordering::SeqCst), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_about_a_resource_new_here_is_asked_again_after_two_seconds() {
        let counting = Arc::new(Counting::default());
        let reviews = Reviews::new(counting.clone());
        let bob = user("bob");
        let asked = || counting.asked.load(Ordering::SeqCst);
        let allowed = async |question: &Question| {
            let answer = reviews.check(&bob, question).await;
            answer.expect("an answer").allowed
        };

        // The kind appeared, and its roles are not there yet.
        let webapps = Question::cluster("list", "platform.example.com", "webapps");
        assert!(!allowed(&webapps).await);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!allowed(&webapps).await);
        assert_eq!(asked(), 1);

        *counting.also.lock().expect("the lock") = Some("bob");
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(allowed(&webapps).await);
        assert_eq!(asked(), 2);

        // A refusal about a resource known for a minute is kept the minute.
        *counting.also.lock().expect("the lock") = None;
        tokio::time::advance(Duration::from_secs(61)).await;
        assert!(!allowed(&webapps).await);
        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(!allowed(&webapps).await);
        assert_eq!(asked(), 3);
    }

    #[test]
    fn a_permission_reads_as_verb_and_resource() {
        assert_eq!(
            list_templates().permission(),
            "list resourcetemplates.appbahn.cloud"
        );
        let mut q = Question::cluster("get", "", "secrets");
        q.namespace = "shop".into();
        assert_eq!(q.permission(), "get secrets in shop");
        let one = Question::object("get", "", "secrets", "shop", "shop-db-toy-binding");
        assert_eq!(one.permission(), "get secrets/shop-db-toy-binding in shop");
    }
}
