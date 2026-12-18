//! `appbahn render`: the objects the controller would apply for an
//! instance, read from a cluster. The instance's template and the contracts
//! are the cluster's, the instance gets its defaults and its checks from
//! the API server in a server-side dry run, and the manifests render in the
//! controller's order with the controller's renderer, each object owned,
//! labelled and annotated as the controller applies it. What a rendered
//! object reads of another is that object as the cluster has it, and the
//! Secrets that `secret()` reads and the binding Secrets of the resources
//! that fill the instance's slots, which give `deps`, are the cluster's.
//! Once the instance is ready, the binding Secret of each contract its
//! template provides follows. The values of the template's secret
//! parameters come from the instance's parameters Secret in the cluster,
//! read as the controller reads it. Secret values are masked unless they
//! are asked for: those of the binding Secret, those of the secret
//! parameters, and those a slot's contract marks secret, wherever the
//! template puts them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use appbahn_api::{
    ContractRef, ContractSpec, PARAMETERS_LABEL, RenderedObject, ResourceTemplateSpec,
};
use appbahn_template::parameters::{ParametersSecret, Unfilled};
use appbahn_template::slots::{self, Filled};
use appbahn_template::{
    MAX_SECRETS, Problem, Read, Renderer, Secrets, Unread, names, objects, refs, secret_outputs,
    with_secrets,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

use crate::cluster::Cluster;
use crate::documents;

/// What a masked secret value shows instead.
pub const MASKED: &str = "<masked>";

/// What to render, and where.
#[derive(Clone, Debug, Default)]
pub struct Request {
    /// A file with one instance.
    pub instance: PathBuf,
    /// Whether secret values show instead of being masked.
    pub show_secrets: bool,
    /// The kubeconfig to read the cluster from, instead of `KUBECONFIG` or
    /// `~/.kube/config`.
    pub kubeconfig: Option<PathBuf>,
    /// The kubeconfig's context, instead of its current one.
    pub context: Option<String>,
}

/// What rendering gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rendering {
    /// The objects to apply, in the order the controller applies them.
    pub objects: Vec<Value>,
    /// Why an object or the binding Secret is not there: what a manifest
    /// waits for, or what failed.
    pub notes: Vec<String>,
    /// Whether something failed, as opposed to waiting for the cluster.
    pub failed: bool,
}

/// Renders the instance with its template in the cluster.
pub async fn render(request: &Request) -> Result<Rendering, String> {
    let instance = read_instance(&request.instance)?;
    let cluster =
        Cluster::connect(request.kubeconfig.as_deref(), request.context.as_deref()).await?;
    let templates = cluster.templates().await?;
    let (template_name, spec) = template_of(&templates, &instance)?;
    let contracts = cluster.contracts().await?;
    let renderer = Renderer::new(&spec)
        .map_err(|r| format!("the template {template_name}: {r}"))?
        // Random values render as a placeholder, so a render is repeatable.
        .with_placeholder_random();
    if let Some(key) = secret_in_spec(&renderer, &instance) {
        return Err(format!(
            "the instance sets the secret parameter {key} in its spec, which its kind has no field for; its value goes in the instance's parameters Secret"
        ));
    }
    let instance = stored(&cluster, &spec, instance).await?;
    let instance = match secret_parameters(&cluster, &renderer, &spec, &instance).await? {
        Ok(filled) if request.show_secrets => filled,
        Ok(filled) => masked(&renderer, filled),
        Err(note) => {
            return Ok(Rendering {
                notes: vec![note],
                failed: true,
                ..Rendering::default()
            });
        }
    };
    let found = appbahn_template::secrets::contracts(&spec, |name| contracts.get(name))
        .map_err(|r| format!("the template {template_name}: {r}"))?;
    let secret_keys = secret_outputs(&spec, &found);
    let mut run = Run {
        cluster: &cluster,
        templates: &templates,
        renderer: &renderer,
        deps: Value::Null,
        namespace: instance["metadata"]["namespace"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        instance: &instance,
        template: template_name,
        contracts: &contracts,
        show_secrets: request.show_secrets,
        secrets: Secrets::new(),
        rendering: Rendering::default(),
    };
    if run.deps(&spec).await?
        && let Some(observed) = run.manifests().await?
        && !renderer.provides().is_empty()
        && let Some(observed) = run.ready(observed)
    {
        run.outputs(&observed, &secret_keys).await?;
    }
    Ok(run.rendering)
}

/// The key of a secret parameter the instance sets in its spec, if it sets
/// one.
fn secret_in_spec(renderer: &Renderer, instance: &Value) -> Option<String> {
    renderer
        .secret_parameters()
        .list()
        .iter()
        .find(|p| {
            p.path
                .iter()
                .try_fold(&instance["spec"], |v, k| v.get(k))
                .is_some()
        })
        .map(|p| p.key())
}

/// The instance with the values of its secret parameters, from its
/// parameters Secret in the cluster, read as the controller reads it. `Err`
/// is the note of why it cannot render.
async fn secret_parameters(
    cluster: &Cluster,
    renderer: &Renderer,
    spec: &ResourceTemplateSpec,
    instance: &Value,
) -> Result<Result<Value, String>, String> {
    let secret = renderer.secret_parameters();
    if secret.list().is_empty() {
        return Ok(Ok(instance.clone()));
    }
    let name = names::parameters_secret(
        instance["metadata"]["name"].as_str().unwrap_or_default(),
        &spec.crd.kind,
    );
    let namespace = instance["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default();
    let found = cluster
        .get("v1", "Secret", namespace, &name)
        .await?
        .map(|s| ParametersSecret {
            labelled: s["metadata"]["labels"][PARAMETERS_LABEL] == "true",
            data: secret_bytes(&s),
        });
    Ok(secret
        .fill_from(instance, &name, found.as_ref())
        .map_err(|unfilled| match unfilled {
            Unfilled::Missing(message) => format!("MissingSecretParameter: {message}"),
            Unfilled::Invalid(message) => message,
        }))
}

/// The instance with the value of each secret parameter it has masked.
fn masked(renderer: &Renderer, mut instance: Value) -> Value {
    for parameter in renderer.secret_parameters().list() {
        let field = parameter
            .path
            .iter()
            .try_fold(&mut instance["spec"], |v, k| v.get_mut(k));
        if let Some(value) = field {
            *value = json!(MASKED);
        }
    }
    instance
}

/// The one instance of the file, with its kind and name.
fn read_instance(file: &Path) -> Result<Value, String> {
    let documents = documents::read(file).map_err(|f| f.to_string())?;
    let [document] = documents.as_slice() else {
        return Err(format!(
            "{}: has {} documents; render takes a file with one instance",
            file.display(),
            documents.len()
        ));
    };
    let value = document.value.clone();
    if !value.is_object() {
        return Err(format!("{}: the instance is not an object", file.display()));
    }
    for field in ["apiVersion", "kind"] {
        if !value[field].as_str().is_some_and(|v| !v.is_empty()) {
            return Err(format!(
                "{}: the instance has no {field}, which its template is found by",
                file.display()
            ));
        }
    }
    if !value["metadata"]["name"]
        .as_str()
        .is_some_and(|n| !n.is_empty())
    {
        return Err(format!(
            "{}: the instance has no metadata.name",
            file.display()
        ));
    }
    Ok(value)
}

/// The name and spec of the template in the cluster that generates the
/// instance's kind, once the controller accepted its current generation.
fn template_of(
    templates: &[Value],
    instance: &Value,
) -> Result<(String, ResourceTemplateSpec), String> {
    let api_version = instance["apiVersion"].as_str().unwrap_or_default();
    let kind = instance["kind"].as_str().unwrap_or_default();
    let generating: Vec<&Value> = templates
        .iter()
        .filter(|t| {
            let crd = &t["spec"]["crd"];
            format!(
                "{}/{}",
                crd["group"].as_str().unwrap_or_default(),
                crd["version"].as_str().unwrap_or_default()
            ) == api_version
                && crd["kind"] == kind
        })
        .collect();
    let template = match generating.as_slice() {
        [one] => *one,
        [] => {
            return Err(format!(
                "no ResourceTemplate in the cluster generates the kind {kind} of {api_version}"
            ));
        }
        several => {
            let names: Vec<&str> = several
                .iter()
                .filter_map(|t| t["metadata"]["name"].as_str())
                .collect();
            return Err(format!(
                "several ResourceTemplates in the cluster generate the kind {kind}: {}",
                names.join(", ")
            ));
        }
    };
    let name = template["metadata"]["name"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let accepted = template["status"]["conditions"]
        .as_array()
        .and_then(|cs| cs.iter().find(|c| c["type"] == "Accepted"));
    match accepted {
        Some(c)
            if c["status"] == "True"
                && c["observedGeneration"] == template["metadata"]["generation"] => {}
        Some(c) if c["status"] == "False" => {
            return Err(format!(
                "the template {name} is not accepted: {}",
                c["message"].as_str().unwrap_or_default()
            ));
        }
        _ => {
            return Err(format!(
                "the controller has not checked the template {name} as it is now; render again once it is accepted"
            ));
        }
    }
    let spec = serde_json::from_value(template["spec"].clone())
        .map_err(|e| format!("the template {name} is not a ResourceTemplate: {e}"))?;
    Ok((name, spec))
}

/// The instance as the controller would read it from the API server: in
/// the context's namespace unless it names one, with its kind's defaults
/// and checked by its CRD, through a server-side dry run.
async fn stored(
    cluster: &Cluster,
    spec: &ResourceTemplateSpec,
    mut instance: Value,
) -> Result<Value, String> {
    if !instance["metadata"]["namespace"].is_string() {
        instance["metadata"]["namespace"] = json!(cluster.namespace());
    }
    let namespace = instance["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if !cluster.has_namespace(&namespace).await? {
        return Err(format!(
            "the namespace {namespace} of the instance does not exist in the cluster"
        ));
    }
    cluster.dry_run(&spec.crd.api_resource(), &instance).await
}

/// One render of an instance, as one reconcile of the controller.
struct Run<'a> {
    cluster: &'a Cluster,
    /// Every template in the cluster.
    templates: &'a [Value],
    renderer: &'a Renderer,
    instance: &'a Value,
    /// What fills the instance's slots.
    deps: Value,
    namespace: String,
    /// The template's name, which every object is labelled with.
    template: String,
    /// Every `Contract` in the cluster, by its object name.
    contracts: &'a BTreeMap<String, ContractSpec>,
    /// Whether secret values show instead of being masked.
    show_secrets: bool,
    /// The Secrets read so far, by the name `secret()` was called with.
    secrets: Secrets,
    rendering: Rendering,
}

impl Run<'_> {
    /// Reads what fills the instance's slots, and what its reference
    /// parameters name, from their binding Secrets in the cluster, as `deps`
    /// and `refs`; returns whether every slot is filled and every binding
    /// Secret there, as the controller waits for them before an instance
    /// first renders.
    async fn deps(&mut self, spec: &ResourceTemplateSpec) -> Result<bool, String> {
        let entries = slots::entries(&spec.requires, self.instance);
        for slot in slots::unfilled(&spec.requires, &entries) {
            self.rendering
                .notes
                .push(format!("the slot {slot:?} is not filled"));
        }
        let mut filled = Vec::new();
        for entry in entries {
            let declared = slots::declared(&spec.requires, &entry.slot);
            let contract = match declared.and_then(|s| s.contract.as_deref()) {
                Some(contract) => ContractRef::parse(contract).ok(),
                // The slot `*` takes the one contract the resource's
                // template provides.
                None => match provided(self.templates, &entry.kind) {
                    Ok(contract) => contract,
                    Err(why) => {
                        self.fail(format!("the {} is filled by {why}", entry.place()));
                        continue;
                    }
                },
            };
            let name = contract
                .as_ref()
                .map(|c| c.name.as_str())
                .unwrap_or_default();
            let binding = names::binding_secret(&entry.name, name);
            let outputs = self.binding(&binding, contract.as_ref()).await?;
            if outputs.is_none() {
                self.rendering.notes.push(format!(
                    "the {} waits for {} {}: its binding Secret {binding} is not in the cluster",
                    entry.place(),
                    entry.kind,
                    entry.name
                ));
            }
            filled.push((
                entry,
                Filled {
                    outputs,
                    binding_secret: binding,
                },
            ));
        }
        let parameters = spec.parameters.clone().unwrap_or(Value::Null);
        let mut given = Vec::new();
        for reference in refs::references(&parameters, &self.instance["spec"]) {
            let contract = ContractRef::parse(&reference.contract).ok();
            let name = contract
                .as_ref()
                .map(|c| c.name.as_str())
                .unwrap_or_default();
            let binding = names::binding_secret(&reference.name, name);
            let outputs = self.binding(&binding, contract.as_ref()).await?;
            if outputs.is_none() {
                self.rendering.notes.push(format!(
                    "the {} waits for {} of {}: its binding Secret {binding} is not in the cluster",
                    reference.place(),
                    reference.name,
                    reference.contract,
                ));
            }
            given.push((
                reference,
                Filled {
                    outputs,
                    binding_secret: binding,
                },
            ));
        }
        self.deps = refs::with_refs(
            slots::value(&spec.requires, &filled),
            refs::value(&refs::contracts(&parameters), &given),
        );
        Ok(self.rendering.notes.is_empty())
    }

    /// The outputs in the binding Secret `name` of a resource that provides
    /// `contract`, if the cluster has it, with the values the contract marks
    /// secret masked unless they are asked for.
    async fn binding(
        &self,
        name: &str,
        contract: Option<&ContractRef>,
    ) -> Result<Option<BTreeMap<String, String>>, String> {
        let secret: BTreeSet<&str> = match (contract, self.show_secrets) {
            (Some(contract), false) => self
                .contracts
                .get(&contract.object_name())
                .into_iter()
                .flat_map(|c| c.keys.iter().filter(|k| k.secret))
                .map(|k| k.name.as_str())
                .collect(),
            _ => BTreeSet::new(),
        };
        Ok(self.secret(name).await?.map(|found| {
            let mut keys = secret_keys(&found);
            keys.remove("type");
            for (key, value) in &mut keys {
                if secret.contains(key.as_str()) {
                    MASKED.clone_into(value);
                }
            }
            keys
        }))
    }

    /// Renders each manifest in the controller's order; a manifest that
    /// cannot render holds back the ones that read it, not the others.
    /// Returns the objects as the cluster would have them, by manifest id,
    /// when every manifest rendered.
    async fn manifests(&mut self) -> Result<Option<BTreeMap<String, Value>>, String> {
        let renderer = self.renderer;
        let owner = objects::owner(self.instance);
        let mut observed = BTreeMap::new();
        let mut applied: Vec<RenderedObject> = Vec::new();
        let mut blocked: Vec<String> = Vec::new();
        for id in renderer.ids() {
            if renderer
                .reads(id)
                .is_some_and(|r| r.iter().any(|r| blocked.contains(r)))
            {
                blocked.push(id.to_owned());
                continue;
            }
            let (instance, deps) = (self.instance, self.deps.clone());
            let rendered = self
                .with_secrets(|secrets| {
                    renderer.render_manifest_with(id, instance, &deps, &observed, secrets)
                })
                .await?;
            let rendered = match rendered {
                Ok(rendered) => rendered,
                Err(problem) => {
                    self.problem(&problem);
                    blocked.push(id.to_owned());
                    continue;
                }
            };
            let entries: Vec<RenderedObject> = rendered.iter().map(objects::entry).collect();
            if let Some(message) = objects::clash(&entries, &applied) {
                self.fail(message);
                blocked.push(id.to_owned());
                continue;
            }
            let mut lives = Map::new();
            let mut refused = false;
            for (object, entry) in rendered.iter().zip(entries) {
                let prepared = objects::prepare(
                    &object.object,
                    &self.namespace,
                    &owner,
                    &self.template,
                    &objects::annotations(object),
                );
                match prepared {
                    Ok(prepared) => {
                        let live = self.live(&prepared).await?;
                        lives.insert(object.key.clone().unwrap_or_default(), live);
                        self.rendering.objects.push(prepared);
                        applied.push(entry);
                    }
                    Err(why) => {
                        self.fail(why);
                        refused = true;
                        break;
                    }
                }
            }
            if refused {
                blocked.push(id.to_owned());
                continue;
            }
            let read = if renderer.has_for_each(id) {
                Value::Object(lives)
            } else {
                lives.into_iter().next().map_or(Value::Null, |(_, v)| v)
            };
            observed.insert(id.to_owned(), read);
        }
        Ok(self.rendering.notes.is_empty().then_some(observed))
    }

    /// The objects, when the instance is ready.
    fn ready(&mut self, observed: BTreeMap<String, Value>) -> Option<BTreeMap<String, Value>> {
        let renderer = self.renderer;
        let why = match renderer.ready(self.instance, &self.deps, &observed) {
            Ok(true) => return Some(observed),
            Ok(false) => {
                format!(
                    "${{{}}} does not hold yet",
                    renderer.ready_when().unwrap_or_default().trim()
                )
            }
            Err(problem) => {
                self.rendering.failed |= matches!(problem, Problem::Failed { .. });
                problem.to_string()
            }
        };
        self.rendering.notes.push(format!(
            "the instance is not ready, so its outputs are not written: {why}"
        ));
        None
    }

    /// Renders the outputs into the binding Secret of each contract the
    /// template provides.
    async fn outputs(
        &mut self,
        observed: &BTreeMap<String, Value>,
        secret: &BTreeSet<String>,
    ) -> Result<(), String> {
        let renderer = self.renderer;
        let (instance, deps) = (self.instance, self.deps.clone());
        let values = match self
            .with_secrets(|secrets| renderer.outputs(instance, &deps, observed, secrets))
            .await?
        {
            Ok(values) => values,
            Err(problem) => {
                self.problem(&problem);
                return Ok(());
            }
        };
        let owner = objects::owner(instance);
        let name = instance["metadata"]["name"].as_str().unwrap_or_default();
        for contract in renderer.provides() {
            let binding = names::binding_secret(name, &contract.name);
            let mut object = objects::binding_secret(&binding, &contract.name, &values);
            if !self.show_secrets
                && let Some(data) = object["data"].as_object_mut()
            {
                for (key, value) in data.iter_mut() {
                    if secret.contains(key) {
                        *value = json!(MASKED);
                    }
                }
            }
            match objects::prepare(
                &object,
                &self.namespace,
                &owner,
                &self.template,
                &objects::binding_annotations(&contract.to_string()),
            ) {
                Ok(prepared) => self.rendering.objects.push(prepared),
                Err(why) => self.fail(why),
            }
        }
        Ok(())
    }

    /// Renders with the Secrets `secret()` reads, read from the cluster as
    /// they are asked for.
    async fn with_secrets<T>(
        &mut self,
        attempt: impl FnMut(&Secrets) -> Result<T, Problem>,
    ) -> Result<Result<T, Problem>, String> {
        let mut secrets = std::mem::take(&mut self.secrets);
        let this = &*self;
        let rendered = with_secrets(&mut secrets, &self.namespace, attempt, |name| async move {
            this.read(&name).await
        })
        .await;
        self.secrets = secrets;
        Ok(rendered?.map_err(|unread| match unread {
            Unread::Problem(problem) => problem,
            Unread::Missing { place, name } => Problem::Waiting {
                place,
                reference: format!("the Secret {name}"),
            },
            Unread::NotAllowed { place, why } => Problem::Failed {
                place,
                message: format!("reads {why}"),
            },
            Unread::TooMany => Problem::Failed {
                place: "the template".to_owned(),
                message: format!("reads more than {MAX_SECRETS} Secrets"),
            },
        }))
    }

    /// Reads the Secret `name` of the instance's namespace: one the
    /// template rendered, as the controller reads it once applied; else the
    /// cluster's.
    async fn read(&self, name: &str) -> Result<Read, String> {
        let rendered = self.rendering.objects.iter().find(|o| {
            o["apiVersion"] == "v1" && o["kind"] == "Secret" && o["metadata"]["name"] == name
        });
        let secret = match rendered {
            Some(object) => self.live(object).await?,
            None => match self.secret(name).await? {
                Some(secret) => secret,
                None => return Ok(Read::Missing),
            },
        };
        Ok(Read::Found(secret_keys(&secret)))
    }

    /// The Secret `name` of the instance's namespace, if the cluster has it.
    async fn secret(&self, name: &str) -> Result<Option<Value>, String> {
        self.cluster
            .get("v1", "Secret", &self.namespace, name)
            .await
    }

    /// An object as the cluster would have it once applied: what the
    /// cluster has of it, with the applied fields over it.
    async fn live(&self, object: &Value) -> Result<Value, String> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let (api_version, kind, name) = (
            text(&object["apiVersion"]),
            text(&object["kind"]),
            text(&object["metadata"]["name"]),
        );
        let mut live = self
            .cluster
            .get(&api_version, &kind, &self.namespace, &name)
            .await?
            .unwrap_or_else(|| json!({}));
        merge(&mut live, object);
        Ok(live)
    }

    fn problem(&mut self, problem: &Problem) {
        self.rendering.failed |= matches!(problem, Problem::Failed { .. });
        self.rendering.notes.push(problem.to_string());
    }

    fn fail(&mut self, message: String) {
        self.rendering.failed = true;
        self.rendering.notes.push(message);
    }
}

/// The one contract the accepted template of `kind` provides, or what is
/// wrong with the kind for a slot that takes any contract.
fn provided(templates: &[Value], kind: &str) -> Result<Option<ContractRef>, String> {
    let providing: Vec<&Value> = templates
        .iter()
        .filter(|t| {
            t["spec"]["crd"]["kind"] == kind
                && t["status"]["conditions"].as_array().is_some_and(|cs| {
                    cs.iter()
                        .any(|c| c["type"] == "Accepted" && c["status"] == "True")
                })
                && t["spec"]["provides"]
                    .as_array()
                    .is_some_and(|p| !p.is_empty())
        })
        .collect();
    match providing.as_slice() {
        [one] => match one["spec"]["provides"].as_array().map(Vec::as_slice) {
            Some([contract]) => Ok(ContractRef::parse(contract.as_str().unwrap_or_default()).ok()),
            _ => Err(format!(
                "the kind {kind}, whose template provides several contracts"
            )),
        },
        [] => Err(format!(
            "the kind {kind}, which no accepted template that provides a contract generates"
        )),
        _ => Err(format!("the kind {kind}, which several templates generate")),
    }
}

/// A Secret's keys, decoded, from its `data` and its `stringData`.
fn secret_keys(secret: &Value) -> BTreeMap<String, String> {
    secret_bytes(secret)
        .into_iter()
        .map(|(k, v)| (k, String::from_utf8_lossy(&v).into_owned()))
        .collect()
}

/// A Secret's keys and their bytes, from its `data` and its `stringData`.
fn secret_bytes(secret: &Value) -> BTreeMap<String, Vec<u8>> {
    let mut keys = BTreeMap::new();
    if let Some(data) = secret["data"].as_object() {
        for (key, value) in data {
            let decoded = STANDARD
                .decode(value.as_str().unwrap_or_default())
                .unwrap_or_default();
            keys.insert(key.clone(), decoded);
        }
    }
    if let Some(data) = secret["stringData"].as_object() {
        for (key, value) in data {
            keys.insert(key.clone(), text(value).into_bytes());
        }
    }
    keys
}

/// A value as text: a string as it is, anything else as JSON.
fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Merges `from` into `into`: maps field by field, anything else replaced.
fn merge(into: &mut Value, from: &Value) {
    match (into, from) {
        (Value::Object(into), Value::Object(from)) => {
            for (key, value) in from {
                match into.get_mut(key) {
                    Some(existing) => merge(existing, value),
                    None => {
                        into.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (into, from) => *into = from.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(name: &str, kind: &str, provides: &[&str], accepted: bool) -> Value {
        json!({
            "metadata": {"name": name, "generation": 2},
            "spec": {"crd": {"group": "templates.example.com", "version": "v1", "kind": kind, "plural": "x"},
                     "templateVersion": "1.0.0",
                     "provides": provides},
            "status": {"conditions": [{"type": "Accepted", "status": if accepted { "True" } else { "False" },
                                       "observedGeneration": 2, "message": "refused"}]},
        })
    }

    fn instance(kind: &str) -> Value {
        json!({"apiVersion": "templates.example.com/v1", "kind": kind, "metadata": {"name": "a"}})
    }

    #[test]
    fn the_template_is_the_one_that_generates_the_instances_kind() {
        let templates = [
            template("db", "Db", &[], true),
            template("queue", "Queue", &[], true),
        ];
        let (name, _) = template_of(&templates, &instance("Queue")).expect("a template");
        assert_eq!(name, "queue");
        let missing = template_of(&templates, &instance("Cache")).expect_err("no template");
        assert!(missing.contains("no ResourceTemplate"), "{missing}");
    }

    #[test]
    fn a_template_not_accepted_for_its_generation_renders_nothing() {
        let refused =
            template_of(&[template("db", "Db", &[], false)], &instance("Db")).expect_err("refused");
        assert_eq!(refused, "the template db is not accepted: refused");
        let mut stale = template("db", "Db", &[], true);
        stale["metadata"]["generation"] = json!(3);
        let unchecked = template_of(&[stale], &instance("Db")).expect_err("not checked yet");
        assert!(unchecked.contains("has not checked"), "{unchecked}");
    }

    #[test]
    fn a_slot_of_any_contract_takes_the_one_its_kind_provides() {
        let templates = [
            template("db", "Db", &["postgresql/v1"], true),
            template("pair", "Pair", &["a/v1", "b/v1"], true),
            template("off", "Off", &["c/v1"], false),
        ];
        assert_eq!(
            provided(&templates, "Db").map(|c| c.map(|c| c.object_name())),
            Ok(Some("postgresql-v1".to_owned()))
        );
        assert!(provided(&templates, "Pair").is_err());
        assert!(provided(&templates, "Off").is_err());
    }

    #[test]
    fn applied_fields_merge_over_what_the_cluster_has() {
        let mut live = json!({"metadata": {"name": "a", "uid": "1"}, "spec": {"size": 1}, "status": {"ready": true}});
        merge(&mut live, &json!({"spec": {"size": 2}}));
        assert_eq!(
            live,
            json!({"metadata": {"name": "a", "uid": "1"}, "spec": {"size": 2}, "status": {"ready": true}})
        );
    }
}
