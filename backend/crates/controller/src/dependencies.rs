//! Slots in the cluster: what fills an instance's slots, and the resources
//! that use an instance.
//!
//! A slot is filled by `ref`, an existing resource of the instance's
//! namespace, which the controller never creates. Its kind is one an
//! accepted template generates, and that template provides the slot's
//! contract; anything else is refused, naming the slot, and so is a cycle
//! of resources that fill each other's slots.
//!
//! What a resource gives a slot is read from its binding Secret for the
//! slot's contract: the outputs, by key, and the Secret's name. A new
//! instance renders nothing until every slot it fills is filled by a ready
//! resource with a binding Secret; once it rendered, a resource that is not
//! ready only turns `DependenciesReady` false, and rendering goes on with
//! the outputs its binding Secret still holds.
//!
//! A reference parameter (`x-appbahn-ref: <contract>`) names a resource of
//! the instance's namespace by its name alone: the one of that name whose
//! template provides the contract, which is refused when resources of
//! several kinds that provide it have that name. It is resolved as a slot
//! is, and listed with the slots in the status, under the parameter that
//! names it; expressions read it from `refs` instead of `deps`.
//!
//! A `ref` may name a resource of another namespace that grants it, as
//! [`crate::sharing`] says: the instance then gets its own tenant of it, and
//! reads the tenant's outputs from its copy of the claim's binding Secret.
//!
//! A resolution that only reads, as `appbahn render` makes, finds what the
//! controller's would without writing: it deletes no claim, makes none and
//! copies no tenant's outputs, which it reads from the claim's binding
//! Secret, where the copy comes from.
//!
//! A resource lists the resources that fill a slot with it in
//! `status.usedBy`, and carries a finalizer while any does, so deleting it
//! waits until none does; a resource being deleted uses nothing, and in a
//! namespace being deleted the finalizer is released at once.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use appbahn_api::{
    CLAIMS_FINALIZER, ClaimConsumer, Consumer, ContractRef, DependencyStatus, ResourceClaim,
    ResourceRef, ResourceTemplate, ResourceTemplateSpec, is_ready,
};
use appbahn_template::names;
use appbahn_template::refs::{self, Reference};
use appbahn_template::slots::{self, Entry, Filled};
use k8s_openapi::api::core::v1::{Namespace, Secret};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use kube::api::{ApiResource, DynamicObject, ListParams};
use kube::runtime::reflector::Store;
use kube::{Api, Client, Error, ResourceExt};
use serde_json::Value;

use crate::sharing::{self, Standing};

/// The reasons of the conditions slots give an instance.
pub mod reason {
    /// A slot is filled by a resource that is not ready yet, or not at all,
    /// and the instance never rendered.
    pub const WAITING_FOR_DEPENDENCIES: &str = "WaitingForDependencies";
    /// A slot is filled by a kind no template generates, or by a resource
    /// whose template does not provide the slot's contract.
    pub const INVALID_DEPENDENCY: &str = "InvalidDependency";
    /// Resources fill each other's slots in a cycle.
    pub const DEPENDENCY_CYCLE: &str = "DependencyCycle";
    /// Every resource that fills a slot is ready.
    pub const DEPENDENCIES_READY: &str = "DependenciesReady";
    /// A resource that fills a slot is not ready.
    pub const DEPENDENCY_NOT_READY: &str = "DependencyNotReady";
    /// The resource is being deleted, and other resources still use it.
    pub const IN_USE: &str = "InUse";
    /// A slot refers to a resource of another namespace that no
    /// `ResourceGrant` there gives to the instance's namespace.
    pub const NOT_GRANTED: &str = "NotGranted";
    /// A slot or a reference parameter names a `ReadWriteOnce` volume
    /// another resource holds.
    pub const VOLUME_IN_USE: &str = "VolumeInUse";
}

/// The contract of a volume, by name: a resource that fills a slot with it,
/// or that a reference names, gives the claim an app mounts.
const VOLUME: &str = "volume";

/// The output of a volume that says how nodes may mount it.
const ACCESS_MODE: &str = "accessMode";

/// The access mode of a volume one node mounts at a time, which one
/// resource uses at most.
const READ_WRITE_ONCE: &str = "ReadWriteOnce";

/// The most resources a search for a cycle visits.
const MAX_VISITS: usize = 256;

/// Why an instance does not render: the reason and message of its
/// `RequirementsMet=False`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub reason: &'static str,
    pub message: String,
}

/// What fills an instance's slots.
#[derive(Clone, Debug, Default)]
pub struct Resolution {
    /// The value of `deps`.
    pub deps: Value,
    /// What fills each slot, as the status lists it; `None` when the slots
    /// were not resolved, so the status keeps what it lists.
    pub statuses: Option<Vec<DependencyStatus>>,
    /// Why the instance does not render, if it does not.
    pub blocked: Option<Blocked>,
    /// The `DependenciesReady` condition: its status, reason and message,
    /// for an instance whose template has slots.
    pub ready: Option<(&'static str, &'static str, String)>,
    /// The binding Secrets read, as `(namespace, name)`, which a change to
    /// reconciles the instance.
    pub secrets: Vec<(String, String)>,
    /// Whether a slot waits for a claim being deleted, whose going sends the
    /// instance no event, so it is reconciled again soon.
    pub pending: bool,
    /// The resources a claim was made on, as `(namespace, kind, name)`, to
    /// reconcile: a new claim sends them no event.
    pub claimed: Vec<(String, String, String)>,
    /// What `deps` is built from.
    pub given: Given,
}

/// What fills each of an instance's slots and what each of its reference
/// parameters names, which `deps` is built from.
#[derive(Clone, Debug, Default)]
pub struct Given {
    /// Each slot's entry, with its contract, such as `postgresql/v1`, and
    /// what fills it.
    pub slots: Vec<(Entry, String, Filled)>,
    /// Each reference, and what it names.
    pub refs: Vec<(Reference, Filled)>,
}

impl Given {
    /// The value of `deps` for an instance of `spec`: nothing, for a
    /// template without slots or reference parameters.
    pub fn deps(&self, spec: &ResourceTemplateSpec) -> Value {
        let parameters = spec.parameters.clone().unwrap_or(Value::Null);
        let referenced = refs::contracts(&parameters);
        if spec.requires.is_empty() && referenced.is_empty() {
            return Value::Null;
        }
        let slots: Vec<(Entry, Filled)> = self
            .slots
            .iter()
            .map(|(entry, _, filled)| (entry.clone(), filled.clone()))
            .collect();
        refs::with_refs(
            slots::value(&spec.requires, &slots),
            refs::value(&referenced, &self.refs),
        )
    }

    /// The outputs each slot's entry and each reference gives, when its
    /// binding Secret was read, with its contract.
    pub fn outputs_mut(&mut self) -> impl Iterator<Item = (&str, &mut BTreeMap<String, String>)> {
        let slots = self
            .slots
            .iter_mut()
            .map(|(_, contract, filled)| (contract.as_str(), &mut filled.outputs));
        let refs = self
            .refs
            .iter_mut()
            .map(|(reference, filled)| (reference.contract.as_str(), &mut filled.outputs));
        slots
            .chain(refs)
            .filter_map(|(contract, outputs)| Some((contract, outputs.as_mut()?)))
    }
}

impl Resolution {
    fn refused(reason: &'static str, message: String) -> Resolution {
        Resolution {
            blocked: Some(Blocked {
                reason,
                message: message.clone(),
            }),
            ready: Some(("False", reason, message)),
            ..Resolution::default()
        }
    }
}

/// The accepted templates, and the client to reach their kinds.
pub struct Kinds<'a> {
    pub client: &'a Client,
    templates: Templates,
    /// Whether a resolution only reads.
    read_only: bool,
}

impl<'a> Kinds<'a> {
    /// The kinds of the templates `templates` holds now.
    pub fn new(client: &'a Client, templates: &Store<ResourceTemplate>) -> Kinds<'a> {
        Kinds {
            client,
            templates: Templates::accepted(templates.state()),
            read_only: false,
        }
    }

    /// The kinds of the accepted ones of `templates`, for a resolution that
    /// only reads.
    pub fn reading(client: &'a Client, templates: Vec<ResourceTemplate>) -> Kinds<'a> {
        Kinds {
            client,
            templates: Templates::accepted(templates.into_iter().map(Arc::new).collect()),
            read_only: true,
        }
    }

    /// The API resource of the kind `kind`, if an accepted template
    /// generates it.
    pub fn resource(&self, kind: &str) -> Option<ApiResource> {
        self.templates
            .generating(kind)
            .first()
            .map(|t| t.spec.crd.api_resource())
    }

    /// The resource of `namespace` that `reference` names: the one of its
    /// name among the kinds whose template provides its contract, with
    /// that template, or the template it would have when it does not exist
    /// and one kind provides the contract; or why it may not be named so:
    /// no template provides the contract, or resources of several kinds
    /// have the name.
    async fn referenced(
        &self,
        namespace: &str,
        reference: &Reference,
    ) -> Result<Result<Referenced, String>, Error> {
        let contract = &reference.contract;
        let kinds = self.templates.providing(contract);
        let place = reference.place();
        if kinds.is_empty() {
            return Ok(Err(format!(
                "the {place} names {}, but no accepted template provides {contract}",
                reference.name
            )));
        }
        let mut providers = Vec::new();
        let mut found = Vec::new();
        let at = format!("the {place}");
        for kind in &kinds {
            let (provider, _) = match self.templates.provider(kind, Some(contract), &at) {
                Ok(provider) => provider,
                Err(message) => return Ok(Err(message)),
            };
            if let Some(object) = self
                .api(&provider, namespace)
                .get_opt(&reference.name)
                .await?
            {
                found.push((provider.clone(), object));
            }
            providers.push(provider);
        }
        Ok(match (found.len(), providers.len()) {
            (1, _) => {
                let (provider, object) = found.remove(0);
                Ok(Referenced {
                    provider: Some(provider),
                    object: Some(object),
                })
            }
            (0, 1) => Ok(Referenced {
                provider: providers.pop(),
                object: None,
            }),
            (0, _) => Ok(Referenced {
                provider: None,
                object: None,
            }),
            _ => Err(format!(
                "the {place} names {}, which is the name of resources of several kinds that provide {contract}: {}; a reference names one, so rename all but one of them",
                reference.name,
                found
                    .iter()
                    .map(|(p, _)| format!("{} {}", p.spec.crd.kind, reference.name))
                    .collect::<Vec<_>>()
                    .join(", "),
            )),
        })
    }

    /// The instances of a kind in a namespace.
    fn api(&self, template: &ResourceTemplate, namespace: &str) -> Api<DynamicObject> {
        Api::namespaced_with(
            self.client.clone(),
            namespace,
            &template.spec.crd.api_resource(),
        )
    }
}

/// The accepted templates, as the store held them at one moment. Every
/// lookup of a resolution reads this one list, so a template deleted or
/// changed while it runs cannot make two lookups disagree.
struct Templates(Vec<Arc<ResourceTemplate>>);

impl Templates {
    /// The accepted ones of `templates`, by name.
    fn accepted(templates: Vec<Arc<ResourceTemplate>>) -> Templates {
        let mut accepted: Vec<_> = templates
            .into_iter()
            .filter(|t| crate::status::accepted(t))
            .collect();
        accepted.sort_by_key(|t| t.name_any());
        Templates(accepted)
    }

    /// The templates that generate `kind`.
    fn generating(&self, kind: &str) -> Vec<Arc<ResourceTemplate>> {
        self.0
            .iter()
            .filter(|t| t.spec.crd.kind == kind)
            .cloned()
            .collect()
    }

    /// The kinds whose templates provide `contract`, sorted.
    fn providing(&self, contract: &str) -> Vec<String> {
        let kinds: BTreeSet<_> = self
            .0
            .iter()
            .filter(|t| t.spec.provides.iter().any(|p| p == contract))
            .map(|t| t.spec.crd.kind.clone())
            .collect();
        kinds.into_iter().collect()
    }

    /// The template that generates `kind` and provides `contract`, with the
    /// contract, or why there is none, for messages about `place`. Without
    /// a contract, for the slot `*`, the template provides one, which the
    /// resource gives.
    fn provider(
        &self,
        kind: &str,
        contract: Option<&str>,
        place: &str,
    ) -> Result<(Arc<ResourceTemplate>, String), String> {
        let generating = self.generating(kind);
        if generating.is_empty() {
            return Err(format!(
                "{place} is filled by the kind {kind}, which no accepted template generates"
            ));
        }
        let Some(contract) = contract else {
            // A template that provides no contract gives no outputs, so it
            // fills no slot, and another kind of the same name is chosen.
            let providing: Vec<_> = generating
                .iter()
                .filter(|t| !t.spec.provides.is_empty())
                .collect();
            return match providing.as_slice() {
                [] => Err(format!(
                    "{place} is filled by the kind {kind}, whose template {} provides no contract, so it gives no outputs",
                    generating[0].name_any()
                )),
                [one] => match one.spec.provides.as_slice() {
                    [contract] => Ok(((*one).clone(), contract.clone())),
                    _ => Err(format!(
                        "{place} is filled by the kind {kind}, whose template {} provides several contracts: {}",
                        one.name_any(),
                        one.spec.provides.join(", ")
                    )),
                },
                _ => Err(format!(
                    "{place} is filled by the kind {kind}, which several templates generate"
                )),
            };
        };
        let providing: Vec<_> = generating
            .iter()
            .filter(|t| t.spec.provides.iter().any(|p| p == contract))
            .collect();
        match providing.as_slice() {
            [one] => Ok(((*one).clone(), contract.to_owned())),
            [] => Err(format!(
                "{place} needs a resource that provides {contract}, but the template {} of the kind {kind} does not provide it",
                generating[0].name_any()
            )),
            _ => Err(format!(
                "{place} is filled by the kind {kind}, which several templates generate"
            )),
        }
    }
}

/// What a reference names: the resource and its template, when it
/// exists, or the template it would have when one kind provides its
/// contract.
struct Referenced {
    provider: Option<Arc<ResourceTemplate>>,
    object: Option<DynamicObject>,
}

/// Resolves what fills the slots of `instance`, an instance of `template`
/// as JSON, and what its reference parameters name: checks each entry and
/// reference, looks for a cycle, and reads what each gives.
pub async fn resolve(
    kinds: &Kinds<'_>,
    template: &ResourceTemplate,
    instance: &Value,
) -> Result<Resolution, Error> {
    let requires = &template.spec.requires;
    let parameters = template.spec.parameters.clone().unwrap_or(Value::Null);
    let referenced = refs::contracts(&parameters);
    if requires.is_empty() && referenced.is_empty() {
        return Ok(Resolution::default());
    }
    let namespace = instance["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default();
    let name = instance["metadata"]["name"].as_str().unwrap_or_default();
    let entries = slots::entries(requires, instance);
    let mut providers = Vec::new();
    for entry in &entries {
        let contract = slots::declared(requires, &entry.slot).and_then(|s| s.contract.as_deref());
        match kinds
            .templates
            .provider(&entry.kind, contract, &entry.place())
        {
            Ok(provider) => providers.push(provider),
            Err(message) => {
                return Ok(Resolution::refused(reason::INVALID_DEPENDENCY, message));
            }
        }
    }
    let references = refs::references(&parameters, &instance["spec"]);
    let mut targets = Vec::new();
    for reference in &references {
        match kinds.referenced(namespace, reference).await? {
            Ok(target) => targets.push(target),
            Err(message) => {
                return Ok(Resolution::refused(reason::INVALID_DEPENDENCY, message));
            }
        }
    }
    for (entry, (provider, contract)) in entries.iter().zip(&providers) {
        if let Some(refusal) = refuse_elsewhere(kinds, namespace, entry, provider, contract).await?
        {
            return Ok(refusal);
        }
    }
    if let Some(cycle) = cycle(kinds, namespace, &template.spec.crd.kind, name, instance).await? {
        return Ok(Resolution::refused(
            reason::DEPENDENCY_CYCLE,
            format!(
                "the resources fill each other's slots in a cycle: {}",
                cycle.join(" → ")
            ),
        ));
    }
    if !kinds.read_only {
        delete_stale(kinds, instance, &entries).await?;
    }

    let mut statuses = Vec::new();
    let mut filled = Vec::new();
    let mut secrets = Vec::new();
    let mut not_ready = Vec::new();
    let mut pending = false;
    let mut made = Vec::new();
    for (entry, (provider, full_contract)) in entries.iter().zip(&providers) {
        let target = &entry.name;
        // The templates were accepted, so the contract is well formed.
        let contract = ContractRef::parse(full_contract)
            .map(|c| c.name)
            .unwrap_or_default();
        if let Some(other) = entry.elsewhere(namespace) {
            let granted = Granted {
                namespace: other,
                contract: &contract,
                full_contract,
            };
            match tenant(kinds, provider, instance, entry, &granted).await? {
                Ok(Tenant {
                    status,
                    given,
                    read,
                    replacing,
                    created,
                }) => {
                    if let Some(old) = &replacing {
                        not_ready.push(format!(
                            "the {} waits until its previous tenant, of {} {} in the namespace {other}, is removed",
                            entry.place(),
                            old.kind,
                            old.name,
                        ));
                    } else if !status.ready {
                        not_ready.push(format!(
                            "the {} waits for its tenant of {} {target} in the namespace {other}, which is not Ready",
                            entry.place(),
                            entry.kind,
                        ));
                    }
                    pending |= replacing.is_some();
                    if created {
                        made.push((other.to_owned(), entry.kind.clone(), target.clone()));
                    }
                    secrets.extend(read);
                    statuses.push(status);
                    filled.push((entry.clone(), full_contract.clone(), given));
                }
                Err(message) => {
                    return Ok(Resolution::refused(reason::INVALID_DEPENDENCY, message));
                }
            }
            continue;
        }
        let object = kinds.api(provider, namespace).get_opt(target).await?;
        let wanted = Wanted {
            place: entry.place(),
            kind: &entry.kind,
            name: target,
            contract: &contract,
        };
        let local = match local(kinds, provider, &wanted, object, instance).await? {
            Ok(local) => local,
            Err(refusal) => return Ok(refusal),
        };
        statuses.push(DependencyStatus {
            slot: entry.slot.clone(),
            entry: entry.entry.clone(),
            kind: entry.kind.clone(),
            name: target.clone(),
            namespace: None,
            claim: None,
            binding_secret: None,
            ready: local.ready,
        });
        not_ready.extend(local.waiting);
        secrets.push((namespace.to_owned(), local.given.binding_secret.clone()));
        filled.push((entry.clone(), full_contract.clone(), local.given));
    }
    let mut given = Vec::new();
    for (reference, target) in references.iter().zip(targets) {
        let contract = ContractRef::parse(&reference.contract)
            .map(|c| c.name)
            .unwrap_or_default();
        let Some(provider) = target.provider else {
            not_ready.push(format!(
                "the {} waits for a resource of {} named {}, which does not exist",
                reference.place(),
                reference.contract,
                reference.name,
            ));
            given.push((
                reference.clone(),
                Filled {
                    outputs: None,
                    binding_secret: names::binding_secret(&reference.name, &contract),
                },
            ));
            continue;
        };
        let kind = &provider.spec.crd.kind;
        let wanted = Wanted {
            place: reference.place(),
            kind,
            name: &reference.name,
            contract: &contract,
        };
        let local = match local(kinds, &provider, &wanted, target.object, instance).await? {
            Ok(local) => local,
            Err(refusal) => return Ok(refusal),
        };
        statuses.push(DependencyStatus {
            slot: reference.parameter.clone(),
            entry: None,
            kind: kind.clone(),
            name: reference.name.clone(),
            namespace: None,
            claim: None,
            binding_secret: None,
            ready: local.ready,
        });
        not_ready.extend(local.waiting);
        secrets.push((namespace.to_owned(), local.given.binding_secret.clone()));
        given.push((reference.clone(), local.given));
    }
    let unfilled = slots::unfilled(requires, &entries);
    let rendered_once = instance["status"]["template"].is_string();
    let empty: Vec<String> = unfilled
        .iter()
        .map(|s| format!("the slot {s:?} is not filled"))
        .collect();
    let waiting = if !empty.is_empty() {
        Some(empty.join("; "))
    } else if !not_ready.is_empty() && !rendered_once {
        Some(not_ready.join("; "))
    } else {
        None
    };
    let ready = if empty.is_empty() && not_ready.is_empty() {
        (
            "True",
            reason::DEPENDENCIES_READY,
            "every resource that fills a slot is Ready".to_owned(),
        )
    } else {
        let mut why = empty;
        why.extend(not_ready);
        ("False", reason::DEPENDENCY_NOT_READY, why.join("; "))
    };
    let given = Given {
        slots: filled,
        refs: given,
    };
    Ok(Resolution {
        deps: given.deps(&template.spec),
        statuses: Some(statuses),
        blocked: waiting.map(|message| Blocked {
            reason: reason::WAITING_FOR_DEPENDENCIES,
            message,
        }),
        ready: Some(ready),
        secrets,
        pending,
        claimed: made,
        given,
    })
}

/// A resource of the instance's namespace that a slot or a reference
/// names.
struct Wanted<'a> {
    /// The slot or parameter, for messages: `slot "db"`.
    place: String,
    kind: &'a str,
    name: &'a str,
    /// The contract's name, such as `postgresql`.
    contract: &'a str,
}

/// What a resource of the instance's namespace gives a slot or a
/// reference.
struct Local {
    given: Filled,
    /// Whether it is Ready and wrote its binding Secret.
    ready: bool,
    /// Why the instance waits for it, while it does.
    waiting: Option<String>,
}

/// What `object`, the resource `wanted` names, gives `instance`, as JSON:
/// its outputs from its binding Secret, and whether it is ready; or the
/// refusal when it is a `ReadWriteOnce` volume another resource holds.
async fn local(
    kinds: &Kinds<'_>,
    provider: &ResourceTemplate,
    wanted: &Wanted<'_>,
    object: Option<DynamicObject>,
    instance: &Value,
) -> Result<Result<Local, Resolution>, Error> {
    let namespace = instance["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default();
    let binding = names::binding_secret(wanted.name, wanted.contract);
    let secrets_api = Api::<Secret>::namespaced(kinds.client.clone(), namespace);
    let ready = object.as_ref().is_some_and(|o| is_ready(&o.data));
    let outputs = secrets_api.get_opt(&binding).await?.map(|secret| {
        let mut keys = crate::secret_text(secret);
        keys.remove("type");
        keys
    });
    let waiting = (!ready || outputs.is_none()).then(|| {
        let why = match (&object, ready) {
            (None, _) => "does not exist",
            (Some(_), false) => "is not Ready",
            (Some(_), true) => "has no binding Secret yet",
        };
        format!(
            "the {} waits for {} {}, which {why}",
            wanted.place, wanted.kind, wanted.name
        )
    });
    if wanted.contract == VOLUME
        && outputs
            .as_ref()
            .and_then(|o| o.get(ACCESS_MODE))
            .is_some_and(|m| m == READ_WRITE_ONCE)
        && let Some(object) = &object
        && let Some(first) = holder(kinds, provider, object, instance).await?
    {
        return Ok(Err(Resolution::refused(
            reason::VOLUME_IN_USE,
            format!(
                "the {} names {} {}, a ReadWriteOnce volume {} {} already uses: one resource at a time uses it",
                wanted.place, wanted.kind, wanted.name, first.kind, first.name,
            ),
        )));
    }
    Ok(Ok(Local {
        ready: ready && outputs.is_some(),
        given: Filled {
            outputs,
            binding_secret: binding,
        },
        waiting,
    }))
}

/// Deletes the claims of `instance`, as JSON, that none of its slots'
/// `entries` is filled with any more, and their copies of the tenants'
/// outputs.
async fn delete_stale(kinds: &Kinds<'_>, instance: &Value, entries: &[Entry]) -> Result<(), Error> {
    let namespace = instance["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default();
    let name = instance["metadata"]["name"].as_str().unwrap_or_default();
    let uid = instance["metadata"]["uid"].as_str().unwrap_or_default();
    let claimed: BTreeSet<(String, String)> = entries
        .iter()
        .filter_map(|e| {
            Some((
                e.elsewhere(namespace)?.to_owned(),
                claim_name(namespace, name, e),
            ))
        })
        .collect();
    let listed = DependencyStatus::from_status(&instance["status"]);
    // Claims are made only while the instance holds the finalizer, so it
    // looks for those its status may not list only then.
    let found = if holds(instance, CLAIMS_FINALIZER) {
        sharing::claims_by(kinds.client, uid).await?
    } else {
        Vec::new()
    };
    for ((other, claim), copy) in stale(&listed, &found, &claimed) {
        tracing::info!(%claim, namespace = %other, "deleting a claim no slot is filled with any more");
        sharing::delete_claim(kinds.client, &other, &claim, false).await?;
        if let Some(copy) = &copy {
            sharing::delete_copy(kinds.client, namespace, copy, uid).await?;
        }
    }
    Ok(())
}

/// Whether the instance, as JSON, holds `finalizer`.
fn holds(instance: &Value, finalizer: &str) -> bool {
    instance["metadata"]["finalizers"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|f| f == finalizer)
}

/// The instance's claims that no entry is filled with, `claimed` listing
/// those that are, as `(namespace, claim)`: those its status lists and
/// those `found` by their label that are not being deleted already, each
/// with the copy of its tenant's credentials.
fn stale(
    listed: &[DependencyStatus],
    found: &[ResourceClaim],
    claimed: &BTreeSet<(String, String)>,
) -> BTreeMap<(String, String), Option<String>> {
    let listed = listed.iter().filter_map(|d| {
        Some((
            (d.namespace.clone()?, d.claim.clone()?),
            d.binding_secret.clone(),
        ))
    });
    let found = found
        .iter()
        .filter(|c| c.metadata.deletion_timestamp.is_none())
        .map(|c| {
            (
                (c.namespace().unwrap_or_default(), c.name_any()),
                Some(c.spec.consumer.binding_secret.clone()),
            )
        });
    listed
        .chain(found)
        .filter(|(key, _)| !claimed.contains(key))
        .collect()
}

/// The claim that holds the tenant of the instance `name` of `namespace`
/// for `entry`, a `ref` to another namespace.
fn claim_name(namespace: &str, name: &str, entry: &Entry) -> String {
    names::claim(namespace, name, &entry.slot, entry.entry.as_deref())
}

/// Why `entry`, a `ref` to a resource of another namespace than the
/// instance's, `namespace`, may not be filled so, if it may not: the
/// template of its kind has no tenancy for the slot's contract, or no grant
/// there gives it to the instance's namespace.
async fn refuse_elsewhere(
    kinds: &Kinds<'_>,
    namespace: &str,
    entry: &Entry,
    provider: &ResourceTemplate,
    contract: &str,
) -> Result<Option<Resolution>, Error> {
    let Some(other) = entry.elsewhere(namespace) else {
        return Ok(None);
    };
    let target = &entry.name;
    let shareable = provider
        .spec
        .tenancy
        .as_ref()
        .is_some_and(|t| t.contract == *contract);
    if !shareable {
        return Ok(Some(Resolution::refused(
            reason::INVALID_DEPENDENCY,
            format!(
                "{} refers to {} {target} in the namespace {other}, but the template {} has no tenancy for {contract}, so its resources cannot be shared with other namespaces",
                entry.place(),
                entry.kind,
                provider.name_any()
            ),
        )));
    }
    let resource = ResourceRef {
        kind: entry.kind.clone(),
        name: target.clone(),
    };
    if !sharing::granted(kinds.client, other, &resource, namespace).await? {
        return Ok(Some(Resolution::refused(
            reason::NOT_GRANTED,
            format!(
                "{} refers to {} {target} in the namespace {other}, and no ResourceGrant in the namespace {other} grants it to the namespace {namespace}",
                entry.place(),
                entry.kind
            ),
        )));
    }
    Ok(None)
}

/// The contract of a slot filled from another namespace.
struct Granted<'a> {
    namespace: &'a str,
    /// The contract's name, such as `postgresql`.
    contract: &'a str,
    /// The contract, such as `postgresql/v1`.
    full_contract: &'a str,
}

/// What the instance's tenant of a granted resource gives a slot's entry.
struct Tenant {
    status: DependencyStatus,
    given: Filled,
    /// The Secrets read, as `(namespace, name)`.
    read: Vec<(String, String)>,
    /// The resource of the entry's previous claim, while it is being
    /// deleted before the entry gets its own.
    replacing: Option<ResourceRef>,
    /// Whether the claim was made now.
    created: bool,
}

/// What the instance's tenant of a granted resource gives `entry`: its
/// status, its outputs from the claim, copied to the instance's namespace,
/// and the Secrets read; or why it cannot be filled. Applies the claim,
/// unless the resource does not exist, once a claim of that name for
/// another resource, or being deleted, is gone: the copy is never read from
/// a claim that is not the tenant of this resource.
async fn tenant(
    kinds: &Kinds<'_>,
    provider: &ResourceTemplate,
    instance: &Value,
    entry: &Entry,
    granted: &Granted<'_>,
) -> Result<Result<Tenant, String>, Error> {
    let namespace = instance["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default();
    let name = instance["metadata"]["name"].as_str().unwrap_or_default();
    let uid = instance["metadata"]["uid"].as_str().unwrap_or_default();
    let target = &entry.name;
    let claim = claim_name(namespace, name, entry);
    let copy = names::tenant_secret(name, &entry.slot, entry.entry.as_deref(), granted.contract);
    let mut tenant = Tenant {
        status: DependencyStatus {
            slot: entry.slot.clone(),
            entry: entry.entry.clone(),
            kind: entry.kind.clone(),
            name: target.clone(),
            namespace: Some(granted.namespace.to_owned()),
            claim: Some(claim.clone()),
            binding_secret: Some(copy.clone()),
            ready: false,
        },
        given: Filled {
            outputs: None,
            binding_secret: copy.clone(),
        },
        read: Vec::new(),
        replacing: None,
        created: false,
    };
    let consumer = ClaimConsumer {
        namespace: namespace.to_owned(),
        kind: instance["kind"].as_str().unwrap_or_default().to_owned(),
        name: name.to_owned(),
        slot: entry.slot.clone(),
        entry: entry.entry.clone(),
        binding_secret: copy.clone(),
    };
    let wanted = ResourceRef {
        kind: entry.kind.clone(),
        name: target.clone(),
    };
    let claims = sharing::claims_api(kinds.client, granted.namespace);
    let existing = claims.get_opt(&claim).await?;
    match sharing::standing(existing.as_ref(), &wanted, &consumer) {
        Standing::Apply => {}
        Standing::Taken(why) => return Ok(Err(format!("{}: {why}", entry.place()))),
        standing @ (Standing::Replace | Standing::Going) => {
            let old = existing.map(|c| c.spec.resource).unwrap_or_default();
            if !kinds.read_only {
                // A claim whose resource is gone has no tenant left to remove.
                let gone = provider_gone(kinds, granted.namespace, &old).await?;
                if standing == Standing::Replace {
                    tracing::info!(%claim, namespace = %granted.namespace, "deleting a claim whose slot refers to another resource now");
                }
                sharing::delete_claim(kinds.client, granted.namespace, &claim, gone).await?;
            }
            tenant.replacing = Some(old);
            return Ok(Ok(tenant));
        }
    }
    let Some(resource) = kinds
        .api(provider, granted.namespace)
        .get_opt(target)
        .await?
    else {
        return Ok(Ok(tenant));
    };
    let found = if kinds.read_only {
        // The claim the controller would make has no tenant yet.
        existing
    } else {
        if let Err(why) =
            sharing::apply_claim(kinds.client, &resource, &claim, (&consumer, uid)).await?
        {
            return Ok(Err(format!("{}: {why}", entry.place())));
        }
        tenant.created = existing.is_none();
        claims.get_opt(&claim).await?
    };
    let Some(found) = found else {
        return Ok(Ok(tenant));
    };
    tenant.read = found
        .status
        .as_ref()
        .and_then(|s| s.binding_secret.clone())
        .map(|s| (granted.namespace.to_owned(), s))
        .into_iter()
        .collect();
    let Some(mut outputs) = sharing::tenant_outputs(kinds.client, &found).await? else {
        return Ok(Ok(tenant));
    };
    let copied = if kinds.read_only {
        sharing::copy_refusal(kinds.client, instance, &copy)
            .await?
            .map_or(Ok(()), Err)
    } else {
        sharing::copy(
            kinds.client,
            instance,
            &copy,
            granted.full_contract,
            &outputs,
        )
        .await?
    };
    if let Err(why) = copied {
        return Ok(Err(format!("{}: {why}", entry.place())));
    }
    outputs.remove("type");
    tenant.status.ready = true;
    tenant.given.outputs = Some(outputs);
    Ok(Ok(tenant))
}

/// Whether the shared resource `resource` of `namespace` is gone, or its
/// namespace is being deleted, so a claim on it has no tenant left to
/// remove.
pub async fn provider_gone(
    kinds: &Kinds<'_>,
    namespace: &str,
    resource: &ResourceRef,
) -> Result<bool, Error> {
    let Some(api_resource) = kinds.resource(&resource.kind) else {
        return Ok(true);
    };
    let api = Api::<DynamicObject>::namespaced_with(kinds.client.clone(), namespace, &api_resource);
    Ok(
        api.get_opt(&resource.name).await?.is_none()
            || terminating(kinds.client, namespace).await?,
    )
}

/// The resources a resource fills slots with, or names in its reference
/// parameters: `(kind, name)` of each, with `instance` as JSON when it is
/// the resource, else read from the cluster.
async fn edges(
    kinds: &Kinds<'_>,
    namespace: &str,
    kind: &str,
    name: &str,
    instance: Option<&Value>,
) -> Result<Vec<(String, String)>, Error> {
    let Some(template) = kinds.templates.generating(kind).into_iter().next() else {
        return Ok(Vec::new());
    };
    let parameters = template.spec.parameters.clone().unwrap_or(Value::Null);
    if template.spec.requires.is_empty() && refs::contracts(&parameters).is_empty() {
        return Ok(Vec::new());
    }
    let value = match instance {
        Some(value) => value.clone(),
        None => match kinds.api(&template, namespace).get_opt(name).await? {
            Some(object) => serde_json::to_value(object).unwrap_or_default(),
            None => return Ok(Vec::new()),
        },
    };
    let mut out: Vec<(String, String)> = slots::entries(&template.spec.requires, &value)
        .iter()
        .filter(|e| e.elsewhere(namespace).is_none())
        .map(|e| (e.kind.clone(), e.name.clone()))
        .collect();
    for reference in refs::references(&parameters, &value["spec"]) {
        if let Ok(Referenced {
            provider: Some(provider),
            object: Some(_),
        }) = kinds.referenced(namespace, &reference).await?
        {
            out.push((provider.spec.crd.kind.clone(), reference.name));
        }
    }
    Ok(out)
}

/// A cycle of resources that fill each other's slots through the instance,
/// as `<kind> <name>` from the instance back to it, if there is one.
async fn cycle(
    kinds: &Kinds<'_>,
    namespace: &str,
    kind: &str,
    name: &str,
    instance: &Value,
) -> Result<Option<Vec<String>>, Error> {
    let start = (kind.to_owned(), name.to_owned());
    let show = |(k, n): &(String, String)| format!("{k} {n}");
    // A search in depth, each step with the edges left to follow.
    let mut path = vec![start.clone()];
    let mut stack = vec![edges(kinds, namespace, kind, name, Some(instance)).await?];
    let mut seen = BTreeSet::from([start.clone()]);
    while let Some(left) = stack.last_mut() {
        let Some(next) = left.pop() else {
            stack.pop();
            path.pop();
            continue;
        };
        if next == start {
            path.push(next);
            return Ok(Some(path.iter().map(show).collect()));
        }
        if !seen.insert(next.clone()) || seen.len() > MAX_VISITS {
            continue;
        }
        let further = edges(kinds, namespace, &next.0, &next.1, None).await?;
        path.push(next);
        stack.push(further);
    }
    Ok(None)
}

/// The resources that fill a slot with `instance`, of the kind `template`
/// generates: the instances of every template with a slot of a contract it
/// provides, in its namespace, that are not being deleted, and for a
/// template with a tenancy, the consumers of its claims that are not being
/// deleted, in their namespaces: of `claims` when given, else of those read
/// now.
pub async fn consumers(
    kinds: &Kinds<'_>,
    template: &ResourceTemplate,
    instance: &DynamicObject,
    claims: Option<&[ResourceClaim]>,
) -> Result<Vec<Consumer>, Error> {
    let namespace = instance.namespace().unwrap_or_default();
    let name = instance.name_any();
    let mut out: BTreeSet<Consumer> = users(kinds, template, &namespace, &name)
        .await?
        .into_iter()
        .map(|(consumer, _)| consumer)
        .collect();
    if template.spec.tenancy.is_some() {
        let kind = &template.spec.crd.kind;
        match claims {
            Some(claims) => out.extend(sharing::consumers(claims)),
            None => {
                let claims = sharing::claims_on(kinds.client, &namespace, kind, &name).await?;
                out.extend(sharing::consumers(&claims));
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// The resources of `namespace` that fill a slot with its resource `name`
/// of the kind `template` generates, or name it in a reference parameter of
/// a contract it provides, and are not being deleted, each as a consumer
/// and as it is.
async fn users(
    kinds: &Kinds<'_>,
    template: &ResourceTemplate,
    namespace: &str,
    name: &str,
) -> Result<Vec<(Consumer, DynamicObject)>, Error> {
    let provides = &template.spec.provides;
    if provides.is_empty() {
        return Ok(Vec::new());
    }
    let kind = &template.spec.crd.kind;
    let mut out = Vec::new();
    for consumer in &kinds.templates.0 {
        let slots = &consumer.spec.requires;
        let parameters = consumer.spec.parameters.clone().unwrap_or(Value::Null);
        let references = refs::contracts(&parameters);
        if !slots
            .values()
            .any(|s| s.contract.as_ref().is_none_or(|c| provides.contains(c)))
            && !references.iter().any(|c| provides.contains(c))
        {
            continue;
        }
        let listed = match kinds
            .api(consumer, namespace)
            .list(&ListParams::default())
            .await
        {
            Ok(list) => list.items,
            // Its kind is not served yet.
            Err(Error::Api(s)) if s.code == 404 => continue,
            Err(e) => return Err(e),
        };
        for user in listed {
            if user.metadata.deletion_timestamp.is_some() {
                continue;
            }
            let value = serde_json::to_value(&user).unwrap_or_default();
            let uses = slots::entries(slots, &value).iter().any(|e| {
                &e.kind == kind
                    && e.elsewhere(namespace).is_none()
                    && e.name == name
                    && slots::declared(slots, &e.slot)
                        .and_then(|s| s.contract.as_ref())
                        .is_none_or(|c| provides.contains(c))
            }) || refs::references(&parameters, &value["spec"])
                .iter()
                .any(|r| r.name == name && provides.contains(&r.contract));
            if uses {
                let consumer = Consumer {
                    kind: consumer.spec.crd.kind.clone(),
                    name: user.name_any(),
                    namespace: None,
                };
                out.push((consumer, user));
            }
        }
    }
    Ok(out)
}

/// The resource that keeps `volume`, a `ReadWriteOnce` volume of the kind
/// `template` generates, from `instance`, as JSON, if another one does.
///
/// A resource holds the volume once its slots last resolved with it: its
/// status lists the volume among what fills its slots, and so do the
/// objects it rendered then. A holder keeps the volume until it no longer
/// names it or is deleted, and any other resource waits, however old.
/// Only while no other resource holds it does the oldest of those that
/// name it get it, by creation, then by kind and name.
async fn holder(
    kinds: &Kinds<'_>,
    template: &ResourceTemplate,
    volume: &DynamicObject,
    instance: &Value,
) -> Result<Option<Consumer>, Error> {
    let namespace = volume.namespace().unwrap_or_default();
    let name = volume.name_any();
    let kind = &template.spec.crd.kind;
    let users = users(kinds, template, &namespace, &name).await?;
    let holds = |status: &Value| {
        DependencyStatus::from_status(status)
            .iter()
            .any(|d| &d.kind == kind && d.name == name && d.namespace.is_none())
    };
    let created: Option<Time> =
        serde_json::from_value(instance["metadata"]["creationTimestamp"].clone()).ok();
    let me = User {
        created,
        consumer: Consumer {
            kind: instance["kind"].as_str().unwrap_or_default().to_owned(),
            name: instance["metadata"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            namespace: None,
        },
        holds: holds(&instance["status"]),
    };
    let others = users.into_iter().map(|(consumer, user)| User {
        created: user.metadata.creation_timestamp.clone(),
        holds: holds(&user.data["status"]),
        consumer,
    });
    Ok(keeper(others, &me))
}

/// A resource that names a volume in a slot.
struct User {
    created: Option<Time>,
    consumer: Consumer,
    /// Whether it holds the volume: its slots last resolved with it.
    holds: bool,
}

impl User {
    /// Its place among the users: by creation, then by kind and name.
    fn age(&self) -> (Option<k8s_openapi::jiff::Timestamp>, &str, &str) {
        (
            self.created.as_ref().map(|t| t.0),
            &self.consumer.kind,
            &self.consumer.name,
        )
    }
}

/// The user among `others` that keeps the volume from `me`, if one does: a
/// holder, the oldest when several hold it, which `me` waits for unless it
/// holds it too and is older; with no other holder, an older user, unless
/// `me` holds it.
fn keeper(others: impl Iterator<Item = User>, me: &User) -> Option<Consumer> {
    let (holders, rest): (Vec<User>, Vec<User>) = others.partition(|u| u.holds);
    let older = |u: &&User| u.age() < me.age();
    let first = |users: &[User], only_older: bool| {
        users
            .iter()
            .filter(|u| !only_older || older(u))
            .min_by(|a, b| a.age().cmp(&b.age()))
            .map(|u| u.consumer.clone())
    };
    if !holders.is_empty() {
        // Two that both hold it, as when both got it at once: the older
        // keeps it.
        first(&holders, me.holds)
    } else if me.holds {
        None
    } else {
        first(&rest, true)
    }
}

/// Whether the namespace is being deleted.
pub async fn terminating(client: &Client, namespace: &str) -> Result<bool, Error> {
    let namespaces = Api::<Namespace>::all(client.clone());
    Ok(namespaces
        .get_opt(namespace)
        .await?
        .is_none_or(|n| n.metadata.deletion_timestamp.is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::jiff::Timestamp;
    use kube::runtime::{reflector, watcher};
    use serde_json::json;

    /// An accepted template named `name` that generates `kind` and provides
    /// `provides`.
    fn template(name: &str, kind: &str, provides: &[&str]) -> ResourceTemplate {
        serde_json::from_value(json!({
            "apiVersion": "appbahn.cloud/v1alpha1",
            "kind": "ResourceTemplate",
            "metadata": {"name": name, "generation": 1},
            "spec": {
                "crd": {"group": "templates.example.com", "kind": kind, "plural": name, "version": "v1"},
                "templateVersion": "1.0.0",
                "provides": provides,
            },
            "status": {"conditions": [{
                "type": "Accepted", "status": "True", "reason": "Accepted", "message": "",
                "lastTransitionTime": "2026-12-16T10:00:00Z", "observedGeneration": 1,
            }]},
        }))
        .expect("a template")
    }

    #[test]
    fn a_reference_resolves_from_the_templates_as_they_were_when_it_began() {
        let (store, mut writer) = reflector::store();
        let gone = template("filled", "Filled", &["toy/v1"]);
        for t in [template("refs", "Refs", &["toy/v1"]), gone.clone()] {
            writer.apply_watcher_event(&watcher::Event::Apply(t));
        }
        let templates = Templates::accepted(store.state());
        // Another kind's template is deleted while the reference is
        // resolved: every kind it lists still has its provider.
        writer.apply_watcher_event(&watcher::Event::Delete(gone));
        let kinds = templates.providing("toy/v1");
        assert_eq!(kinds, ["Filled", "Refs"]);
        for kind in &kinds {
            let (provider, contract) = templates
                .provider(kind, Some("toy/v1"), "the parameter")
                .expect("a provider");
            assert_eq!(
                (&provider.spec.crd.kind, contract.as_str()),
                (kind, "toy/v1")
            );
        }
        // The next resolution no longer sees it.
        assert_eq!(
            Templates::accepted(store.state()).providing("toy/v1"),
            ["Refs"]
        );

        // A kind that several templates generate is still refused.
        writer.apply_watcher_event(&watcher::Event::Apply(template(
            "refs-too",
            "Refs",
            &["toy/v1"],
        )));
        assert_eq!(
            Templates::accepted(store.state())
                .provider("Refs", Some("toy/v1"), "the parameter")
                .err(),
            Some(
                "the parameter is filled by the kind Refs, which several templates generate".into()
            )
        );
    }

    #[test]
    fn the_stale_claims_are_those_no_entry_is_filled_with_whether_listed_or_found() {
        let status = |claim: &str| DependencyStatus {
            slot: "db".into(),
            entry: None,
            kind: "Postgres".into(),
            name: "pg".into(),
            namespace: Some("data".into()),
            claim: Some(claim.into()),
            binding_secret: Some(format!("{claim}-copy")),
            ready: true,
        };
        let found = |claim: &str, deleting: bool| -> ResourceClaim {
            let mut found = ResourceClaim::new(
                claim,
                appbahn_api::ResourceClaimSpec {
                    resource: ResourceRef::default(),
                    consumer: ClaimConsumer {
                        binding_secret: format!("{claim}-found"),
                        ..Default::default()
                    },
                },
            );
            found.metadata.namespace = Some("data".into());
            if deleting {
                found.metadata.deletion_timestamp = Some(Time(Timestamp::UNIX_EPOCH));
            }
            found
        };
        let local = DependencyStatus {
            namespace: None,
            claim: None,
            ..status("x")
        };
        let key = |claim: &str| ("data".to_owned(), claim.to_owned());
        let claimed = BTreeSet::from([key("kept"), key("kept-found")]);
        let stale = stale(
            &[status("kept"), status("dropped"), local],
            &[
                found("kept-found", false),
                found("unlisted", false),
                found("going", true),
            ],
            &claimed,
        );
        assert_eq!(
            stale,
            BTreeMap::from([
                (key("dropped"), Some("dropped-copy".to_owned())),
                (key("unlisted"), Some("unlisted-found".to_owned())),
            ])
        );
    }

    #[test]
    fn the_holder_keeps_a_volume_and_only_without_one_the_oldest_gets_it() {
        let user = |seconds: i64, name: &str, holds: bool| User {
            created: Some(Time(Timestamp::from_second(seconds).expect("a time"))),
            consumer: Consumer {
                kind: "WebApp".into(),
                name: name.into(),
                namespace: None,
            },
            holds,
        };
        let named = |name: &str| Some(user(0, name, false).consumer);
        let keeper_of = |others: Vec<User>, me: User| keeper(others.into_iter(), &me);

        // Nobody holds it yet: the oldest gets it; a tie goes by name.
        let fresh = || {
            vec![
                user(20, "second", false),
                user(10, "first", false),
                user(10, "first-too", false),
            ]
        };
        assert_eq!(keeper_of(fresh(), user(10, "first", false)), None);
        assert_eq!(
            keeper_of(fresh(), user(10, "first-too", false)),
            named("first")
        );
        assert_eq!(keeper_of(fresh(), user(30, "third", false)), named("first"));

        // An older app that adds a slot naming a volume a newer one holds
        // waits for it; the holder keeps it.
        assert_eq!(
            keeper_of(vec![user(20, "newer", true)], user(10, "older", false)),
            named("newer")
        );
        assert_eq!(
            keeper_of(vec![user(10, "older", false)], user(20, "newer", true)),
            None
        );

        // Two that both hold it: the older keeps it.
        assert_eq!(
            keeper_of(vec![user(10, "a", true)], user(20, "b", true)),
            named("a")
        );
        assert_eq!(
            keeper_of(vec![user(20, "b", true)], user(10, "a", true)),
            None
        );

        // Once the holder lets it go, the oldest of the others gets it.
        assert_eq!(
            keeper_of(vec![user(10, "older", false)], user(20, "newer", false)),
            named("older")
        );
    }

    #[test]
    fn deps_are_built_from_what_is_given_with_each_value_as_its_contract_names_it() {
        let spec: ResourceTemplateSpec = serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Web", "plural": "webs", "version": "v1"},
            "templateVersion": "1.0.0",
            "requires": {"db": {"contract": "toy/v1"}},
        }))
        .expect("a template");
        let outputs = |password: &str| {
            Some(BTreeMap::from([
                ("host".to_owned(), "db-server".to_owned()),
                ("password".to_owned(), password.to_owned()),
            ]))
        };
        let entry = Entry {
            slot: "db".to_owned(),
            entry: None,
            kind: "Db".to_owned(),
            name: "db".to_owned(),
            namespace: Some("data".to_owned()),
        };
        let filled = Filled {
            outputs: outputs("s3cret"),
            binding_secret: "web-db-toy-tenant".to_owned(),
        };
        let mut given = Given {
            slots: vec![(entry, "toy/v1".to_owned(), filled)],
            refs: Vec::new(),
        };
        for (contract, outputs) in given.outputs_mut() {
            assert_eq!(contract, "toy/v1");
            outputs.insert("password".to_owned(), "<masked>".to_owned());
        }
        assert_eq!(
            given.deps(&spec),
            json!({
                "db": {"bindingSecret": "web-db-toy-tenant",
                       "outputs": {"host": "db-server", "password": "<masked>"}},
                "@refs": {},
            })
        );
        let bare: ResourceTemplateSpec = serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Web", "plural": "webs", "version": "v1"},
            "templateVersion": "1.0.0",
        }))
        .expect("a template");
        assert_eq!(Given::default().deps(&bare), Value::Null);
    }
}
