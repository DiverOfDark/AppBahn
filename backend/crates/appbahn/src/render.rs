//! `appbahn render`: the objects the controller would apply for an
//! instance, without a cluster. The template is checked as the controller
//! checks it, the instance gets its parameters' defaults as the API server
//! gives them, and the manifests render in the controller's order with the
//! controller's renderer, each object owned, labelled and annotated as the
//! controller applies it. What the cluster would add comes from a file of
//! fixtures: the fields of rendered objects the API server or an operator
//! sets, such as their status, and the Secrets that `secret()` reads. Once
//! the instance is ready, the binding Secret of each contract its template
//! provides follows, with its secret values masked unless they are asked
//! for.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use appbahn_api::{RenderedObject, ResourceTemplateSpec};
use appbahn_template::{
    MAX_SECRETS, Problem, Read, Renderer, Secrets, Step, Unread, names, objects, secret_outputs,
    with_secrets,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

use crate::documents::{self, Document, Fault};
use crate::lint;

/// What a masked secret value shows instead.
pub const MASKED: &str = "<masked>";

/// What to render.
#[derive(Clone, Debug, Default)]
pub struct Request {
    /// A file with the `ResourceTemplate`, and maybe the `Contract`s it
    /// provides.
    pub template: PathBuf,
    /// A file with one instance of the template's kind.
    pub instance: PathBuf,
    /// A file of objects as the cluster has them: rendered objects with the
    /// fields the cluster sets, and Secrets.
    pub fixtures: Option<PathBuf>,
    /// Files with more `Contract`s.
    pub contracts: Vec<PathBuf>,
    /// Whether the binding Secret shows its secret values.
    pub show_secrets: bool,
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
    /// Whether something waits for a value the cluster would set, which
    /// the fixtures can give.
    pub waiting: bool,
}

/// Renders the instance with the template.
pub fn render(request: &Request) -> Result<Rendering, Fault> {
    let documents = documents::read(&request.template)?;
    let mut contract_documents = documents.clone();
    for file in &request.contracts {
        contract_documents.extend(documents::read(file)?);
    }
    let (contracts, invalid) = lint::contracts(&contract_documents);
    if let Some(fault) = invalid.into_iter().next() {
        return Err(fault);
    }
    let templates: Vec<&Document> = documents
        .iter()
        .filter(|d| d.is(&lint::api_version(), "ResourceTemplate"))
        .collect();
    let [document] = templates.as_slice() else {
        return Err(Fault {
            file: request.template.clone(),
            at: documents::Position { line: 1, column: 1 },
            message: format!(
                "has {} ResourceTemplates; render takes a file with one",
                templates.len()
            ),
        });
    };
    let spec = lint::template(document)?;
    let checked = lint::check_template(document, &spec, &contracts)?;
    let renderer = Renderer::new(&spec).map_err(|r| lint::fault(document, &r))?;
    let template_name = document.value["metadata"]["name"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let instance = instance(&request.instance, &spec, &checked.parameters)?;
    let fixtures = match &request.fixtures {
        Some(file) => documents::read(file)?
            .into_iter()
            .map(|d| d.value)
            .collect(),
        None => Vec::new(),
    };
    let found = appbahn_template::secrets::contracts(&spec, |name| contracts.get(name))
        .map_err(|r| lint::fault(document, &r))?;
    let secret_keys = secret_outputs(&spec, &found);
    let mut run = Run {
        renderer: &renderer,
        instance: &instance,
        namespace: instance["metadata"]["namespace"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        template: template_name,
        fixtures: &fixtures,
        secrets: Secrets::new(),
        rendering: Rendering::default(),
    };
    if let Some(observed) = run.manifests()
        && !renderer.provides().is_empty()
        && let Some(observed) = run.ready(observed)
    {
        run.outputs(&observed, &secret_keys, request.show_secrets);
    }
    Ok(run.rendering)
}

/// The instance as the controller reads it from the API server: of the
/// template's kind, in a namespace, with the defaults of its parameters.
fn instance(file: &Path, spec: &ResourceTemplateSpec, parameters: &Value) -> Result<Value, Fault> {
    let documents = documents::read(file)?;
    let [document] = documents.as_slice() else {
        return Err(Fault {
            file: file.to_owned(),
            at: documents::Position { line: 1, column: 1 },
            message: format!(
                "has {} documents; render takes a file with one instance",
                documents.len()
            ),
        });
    };
    let crd = &spec.crd;
    let api_version = format!("{}/{}", crd.group, crd.version);
    let mut value = document.value.clone();
    if !value.is_object() {
        return Err(document.fault(&[], "the instance is not an object"));
    }
    for (field, expected) in [("apiVersion", &api_version), ("kind", &crd.kind)] {
        match value.get(field) {
            None | Some(Value::Null) => value[field] = json!(expected),
            Some(found) if found == expected.as_str() => {}
            Some(found) => {
                return Err(document.fault(
                    &[Step::Key(field.to_owned())],
                    format!(
                        "the instance's {field} is {found}, but the template's kind has {expected}"
                    ),
                ));
            }
        }
    }
    if !value["metadata"]["name"]
        .as_str()
        .is_some_and(|n| !n.is_empty())
    {
        return Err(document.fault(
            &[Step::Key("metadata".into())],
            "the instance has no metadata.name",
        ));
    }
    if !value["metadata"]["namespace"].is_string() {
        value["metadata"]["namespace"] = json!("default");
    }
    if value["spec"].is_object() {
        let schema = appbahn_template::spec_schema(parameters);
        appbahn_template::apply_defaults(&schema, &mut value["spec"]);
    }
    Ok(value)
}

/// One render of an instance, as one reconcile of the controller.
struct Run<'a> {
    renderer: &'a Renderer,
    instance: &'a Value,
    namespace: String,
    /// The template's name, which every object is labelled with.
    template: String,
    fixtures: &'a [Value],
    /// The Secrets read so far, by the name `secret()` was called with.
    secrets: Secrets,
    rendering: Rendering,
}

impl Run<'_> {
    /// Renders each manifest in the controller's order; a manifest that
    /// cannot render holds back the ones that read it, not the others.
    /// Returns the objects as the cluster would have them, by manifest id,
    /// when every manifest rendered.
    fn manifests(&mut self) -> Option<BTreeMap<String, Value>> {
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
            let instance = self.instance;
            let rendered = self.with_secrets(|secrets| {
                renderer.render_manifest_with(id, instance, &observed, secrets)
            });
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
                        lives.insert(object.key.clone().unwrap_or_default(), self.live(&prepared));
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
        self.rendering.notes.is_empty().then_some(observed)
    }

    /// The objects, when the instance is ready.
    fn ready(&mut self, observed: BTreeMap<String, Value>) -> Option<BTreeMap<String, Value>> {
        let renderer = self.renderer;
        let why = match renderer.ready(self.instance, &observed) {
            Ok(true) => return Some(observed),
            Ok(false) => {
                self.rendering.waiting = true;
                format!(
                    "${{{}}} does not hold yet",
                    renderer.ready_when().unwrap_or_default().trim()
                )
            }
            Err(problem) => {
                self.rendering.failed |= matches!(problem, Problem::Failed { .. });
                self.rendering.waiting |= matches!(problem, Problem::Waiting { .. });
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
    fn outputs(
        &mut self,
        observed: &BTreeMap<String, Value>,
        secret: &std::collections::BTreeSet<String>,
        show_secrets: bool,
    ) {
        let renderer = self.renderer;
        let instance = self.instance;
        let values =
            match self.with_secrets(|secrets| renderer.outputs(instance, observed, secrets)) {
                Ok(values) => values,
                Err(problem) => {
                    self.problem(&problem);
                    return;
                }
            };
        let owner = objects::owner(instance);
        let name = instance["metadata"]["name"].as_str().unwrap_or_default();
        for contract in renderer.provides() {
            let binding = names::binding_secret(name, &contract.name);
            let mut object = objects::binding_secret(&binding, &contract.name, &values);
            if !show_secrets && let Some(data) = object["data"].as_object_mut() {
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
    }

    /// Renders with the Secrets `secret()` reads, read from the fixtures as
    /// they are asked for.
    fn with_secrets<T>(
        &mut self,
        attempt: impl FnMut(&Secrets) -> Result<T, Problem>,
    ) -> Result<T, Problem> {
        let mut secrets = std::mem::take(&mut self.secrets);
        let reading = with_secrets(&mut secrets, attempt, |name| {
            std::future::ready(Ok::<_, Infallible>(self.read(&name)))
        });
        // Reading a fixture never waits, so the first poll finishes.
        let Poll::Ready(Ok(rendered)) = pin!(reading).poll(&mut Context::from_waker(Waker::noop()))
        else {
            unreachable!("reading fixtures never waits");
        };
        self.secrets = secrets;
        rendered.map_err(|unread| match unread {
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
        })
    }

    /// Reads the Secret `name`, `name` or `<namespace>/<name>`: one the
    /// template rendered, with what its fixture adds, as the controller
    /// reads it once applied; else one of the fixtures.
    fn read(&self, name: &str) -> Read {
        let (namespace, name) = name.split_once('/').unwrap_or((&self.namespace, name));
        if namespace != self.namespace {
            return Read::NotAllowed(format!(
                "the Secret {name} in the namespace {namespace}; nothing outside the instance's namespace, {}, may be read",
                self.namespace
            ));
        }
        let rendered = self.rendering.objects.iter().find(|o| {
            o["apiVersion"] == "v1" && o["kind"] == "Secret" && o["metadata"]["name"] == name
        });
        let secret = match rendered {
            Some(object) => self.live(object),
            None => match self.fixture("v1", "Secret", name) {
                Some(fixture) => fixture.clone(),
                None => return Read::Missing,
            },
        };
        let mut keys = BTreeMap::new();
        if let Some(data) = secret["data"].as_object() {
            for (key, value) in data {
                let decoded = STANDARD
                    .decode(value.as_str().unwrap_or_default())
                    .unwrap_or_default();
                keys.insert(key.clone(), String::from_utf8_lossy(&decoded).into_owned());
            }
        }
        if let Some(data) = secret["stringData"].as_object() {
            for (key, value) in data {
                keys.insert(key.clone(), text(value));
            }
        }
        Read::Found(keys)
    }

    /// The fixture of an object in the instance's namespace, if there is one.
    fn fixture(&self, api_version: &str, kind: &str, name: &str) -> Option<&Value> {
        self.fixtures.iter().find(|f| {
            f["apiVersion"] == api_version
                && f["kind"] == kind
                && f["metadata"]["name"] == name
                && f["metadata"]["namespace"]
                    .as_str()
                    .is_none_or(|ns| ns == self.namespace)
        })
    }

    /// An object as the cluster would have it once applied: as applied, with
    /// the fields its fixture gives.
    fn live(&self, object: &Value) -> Value {
        let mut live = object.clone();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        if let Some(fixture) = self.fixture(
            &text(&object["apiVersion"]),
            &text(&object["kind"]),
            &text(&object["metadata"]["name"]),
        ) {
            merge(&mut live, fixture);
        }
        live
    }

    fn problem(&mut self, problem: &Problem) {
        self.rendering.failed |= matches!(problem, Problem::Failed { .. });
        self.rendering.waiting |= matches!(problem, Problem::Waiting { .. });
        self.rendering.notes.push(problem.to_string());
    }

    fn fail(&mut self, message: String) {
        self.rendering.failed = true;
        self.rendering.notes.push(message);
    }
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
