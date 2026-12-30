//! The Secrets an instance's expressions read with `secret(name)`: which
//! ones a reconcile may read, and which instance read which, so a change to
//! one reconciles its readers.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use appbahn_template::{Applied, Problem, Read, Secrets, Unread, with_secrets};
use k8s_openapi::api::core::v1::Secret;
use kube::api::DynamicObject;
use kube::runtime::reflector::ObjectRef;
use kube::{Api, Client, Error};
use serde_json::{Map, Value};

/// The objects of one kind each instance read in its last reconcile, such
/// as the Secrets it read with `secret()`, by their namespace and name.
#[derive(Default)]
pub(crate) struct Reads(Mutex<HashMap<ObjectName, HashSet<ObjectRef<DynamicObject>>>>);

/// An object's namespace and name.
type ObjectName = (String, String);

impl Reads {
    /// Forgets what `instance` read, before a reconcile reads again.
    pub(crate) fn forget(&self, instance: &ObjectRef<DynamicObject>) {
        let mut reads = self.0.lock().expect("the reads lock");
        reads.retain(|_, readers| {
            readers.remove(instance);
            !readers.is_empty()
        });
    }

    /// Notes that `instance` read the object `name` in `namespace`.
    pub(crate) fn note(&self, namespace: &str, name: &str, instance: &ObjectRef<DynamicObject>) {
        self.0
            .lock()
            .expect("the reads lock")
            .entry((namespace.to_owned(), name.to_owned()))
            .or_default()
            .insert(instance.clone());
    }

    /// The instances that read the object `name` in `namespace`.
    pub(crate) fn readers(&self, namespace: &str, name: &str) -> Vec<ObjectRef<DynamicObject>> {
        self.0
            .lock()
            .expect("the reads lock")
            .get(&(namespace.to_owned(), name.to_owned()))
            .map(|readers| readers.iter().cloned().collect())
            .unwrap_or_default()
    }
}

/// The Secrets a reconcile's expressions read with `secret()`, each read
/// once, and what decides whether one may be read.
pub(crate) struct SecretReader<'a> {
    pub(crate) client: &'a Client,
    pub(crate) namespace: String,
    /// Where the Secrets the instance reads are noted, and the instance.
    pub(crate) reads: (&'a Reads, ObjectRef<DynamicObject>),
    pub(crate) secrets: Secrets,
    /// What the instance applied so far, which decides what it may read.
    pub(crate) applied: Applied,
}

impl SecretReader<'_> {
    /// Runs `attempt`, a render, with the Secrets read so far, reading each
    /// Secret it asks for.
    pub(crate) async fn with_secrets<T>(
        &mut self,
        attempt: impl FnMut(&Secrets) -> Result<T, Problem>,
    ) -> Result<Result<T, Unread>, Error> {
        let mut secrets = std::mem::take(&mut self.secrets);
        let this = &*self;
        let rendered = with_secrets(&mut secrets, &self.namespace, attempt, |name| async move {
            this.read(&name).await
        })
        .await;
        self.secrets = secrets;
        rendered
    }

    /// Notes the objects of a manifest as the API server has them.
    pub(crate) fn applied(&mut self, lives: &Map<String, Value>) {
        for live in lives.values() {
            self.applied.note(live);
        }
    }

    /// Reads the Secret `name` of the instance's namespace, which an
    /// expression named.
    async fn read(&self, name: &str) -> Result<Read, kube::Error> {
        let namespace = &self.namespace;
        let (reads, instance) = &self.reads;
        reads.note(namespace, name, instance);
        let api = Api::<Secret>::namespaced(self.client.clone(), namespace);
        let secret = match api.get_opt(name).await {
            Ok(Some(secret)) => secret,
            Ok(None) => return Ok(Read::Missing),
            Err(kube::Error::Api(s)) if s.code == 400 || s.code == 422 => {
                return Ok(Read::NotAllowed(format!(
                    "the Secret {name:?}, which is not a valid name"
                )));
            }
            Err(e) => return Err(e),
        };
        let owners = secret.metadata.owner_references.iter().flatten();
        if let Some(why) = self.applied.refusal(name, owners.map(|o| o.uid.as_str())) {
            return Ok(Read::NotAllowed(why));
        }
        Ok(Read::Found(crate::secret_text(secret)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kube::api::ApiResource;
    use kube::api::GroupVersionKind;

    #[test]
    fn a_secret_reconciles_the_instances_that_read_it_last() {
        let web =
            ApiResource::from_gvk(&GroupVersionKind::gvk("templates.example.com", "v1", "Web"));
        let a = ObjectRef::new_with("a", web.clone()).within("prod");
        let b = ObjectRef::new_with("b", web).within("prod");
        let reads = Reads::default();
        reads.note("prod", "db-app", &a);
        reads.note("prod", "db-app", &b);
        reads.note("prod", "other", &a);
        let both: HashSet<_> = reads.readers("prod", "db-app").into_iter().collect();
        assert_eq!(both, HashSet::from([a.clone(), b.clone()]));
        reads.forget(&a);
        assert_eq!(reads.readers("prod", "db-app"), [b]);
        assert!(reads.readers("prod", "other").is_empty());
        assert!(reads.readers("dev", "db-app").is_empty());
    }
}
