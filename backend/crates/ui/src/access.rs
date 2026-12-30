//! What a person may do, from `SubjectAccessReview`s the UI makes for them:
//! one review per person, namespace, resource and verb, its answer reused for
//! about a minute. A review runs through the cluster's whole authorizer chain,
//! webhooks included, so its answer is the cluster's own.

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

type Key = (User, Question);

/// The answers of the last minute, shared by every request and connection of
/// a person.
pub struct Reviews<R> {
    reviewer: R,
    entries: Mutex<HashMap<Key, Arc<Entry>>>,
}

impl<R: Reviewer> Reviews<R> {
    pub fn new(reviewer: R) -> Reviews<R> {
        Reviews {
            reviewer,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The answer to the question for the person: reused while it is younger
    /// than the TTL, and asked once however many requests wait for it.
    pub async fn check(&self, user: &User, question: &Question) -> Result<Answer, String> {
        let entry = {
            let mut entries = self.entries.lock().expect("the reviews lock");
            let now = Instant::now();
            let key = (user.clone(), question.clone());
            match entries.get(&key) {
                Some(e) if now.duration_since(e.made) < TTL => e.clone(),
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
    }

    impl Reviewer for Arc<Counting> {
        async fn review(&self, user: &User, _: &Question) -> Result<Answer, String> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
            Ok(Answer {
                allowed: user.username == "alice",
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
