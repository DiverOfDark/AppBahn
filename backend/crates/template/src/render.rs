//! Rendering: an instance of a template's kind, and the objects of its
//! manifests that already exist, in; the objects to apply out, in the order
//! their references ask.
//!
//! A string holding one expression, `${…}` and nothing else, becomes the
//! expression's value with its type, so `replicas: ${params.replicas}` is a
//! number. Expressions inside other text are written into it. Expressions
//! see the instance's parameters as `params`, the instance as `resource`, and
//! each manifest's object by its id. A manifest with `forEach` renders one
//! object per item of its list, each with `each` bound to the item and
//! identified by its `key`; other manifests see it as a map from key to
//! object. `secret(name)` reads the keys of a Secret, which the caller
//! looks up and passes in: an expression that reads one it was not given
//! stops with [`Problem::Secret`]. Rendering is deterministic: the same
//! template, instance, objects and Secrets give byte-identical output, and
//! the order of a list's items changes nothing.
//!
//! The outputs render once the instance is ready, each to text. No error
//! shows a value an expression gave, only what kind of value it was, and an
//! expression that may read a secret value fails without the evaluator's
//! message, which may quote what it read: so no secret value reaches a
//! status or a log.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use appbahn_api::{ContractRef, ResourceTemplateSpec};
use appbahn_cel::{Bindings, EvalError, Program, Type, Value as Cel};
use serde_json::{Map, Value};

use crate::check::{self, ForEach, Rejection, Source, expressions, is_call, roots};
use crate::path::{FieldPath, at};
use crate::secrets::{self, SECRET_FUNCTION};

/// The Secrets `secret()` reads, by name: each its keys, with their values.
pub type Secrets = BTreeMap<String, BTreeMap<String, String>>;

/// A template, checked and compiled, ready to render instances.
pub struct Renderer {
    params: Type,
    resource: Type,
    /// In the order to apply them.
    manifests: Vec<Compiled>,
    ready_when: Option<(String, Program)>,
    outputs: Vec<Output>,
    provides: Vec<ContractRef>,
    /// The expressions that read a secret value, by their text.
    secret_reads: BTreeSet<String>,
}

/// One output, compiled.
struct Output {
    key: String,
    text: String,
    programs: BTreeMap<String, Program>,
    /// The manifest ids its expressions read.
    reads: BTreeSet<String>,
}

impl fmt::Debug for Renderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Renderer")
            .field("manifests", &self.ids().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

struct Compiled {
    id: String,
    template: Value,
    /// Each expression's program, by its text.
    programs: BTreeMap<String, Program>,
    /// The manifest ids its expressions read.
    reads: BTreeSet<String>,
    yields: Vec<FieldPath>,
    for_each: Option<ForEach>,
    /// Whether its object holds secret values.
    secret: bool,
}

/// One manifest's object, ready to apply.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    /// The manifest's id.
    pub id: String,
    /// The object, every expression replaced by its value.
    pub object: Value,
    /// The fields the object yields: set when it is created, never taken
    /// back.
    pub yields: Vec<FieldPath>,
    /// The key of its item, for a manifest with `forEach`.
    pub key: Option<String>,
    /// Whether the object holds secret values: it is a Secret, or its
    /// manifest lists fields under `inlineSecrets`.
    pub secret: bool,
}

/// Why a manifest, or the readiness check, has no result yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// A value an expression reads is not there yet: the object of another
    /// manifest that is not applied, or a field of it that is not written
    /// yet, such as its status.
    Waiting {
        /// Where: `manifest "app" at data.uid`, or `readyWhen`.
        place: String,
        /// What it waits for: the expression, such as `cm.metadata.uid`.
        reference: String,
    },
    /// The template cannot render this instance: an expression failed, or
    /// the object it gave cannot be applied.
    Failed {
        /// Where, as for [`Problem::Waiting`].
        place: String,
        /// What went wrong.
        message: String,
    },
    /// An expression reads a Secret with `secret(name)` that was not given:
    /// the caller decides whether it may be read, and renders again with it.
    Secret {
        /// Where, as for [`Problem::Waiting`].
        place: String,
        /// The name `secret()` was called with.
        name: String,
    },
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Waiting { place, reference } => write!(f, "{place} waits for {reference}"),
            Problem::Failed { place, message } => write!(f, "{place}: {message}"),
            Problem::Secret { place, name } => write!(f, "{place} reads the Secret {name}"),
        }
    }
}

impl std::error::Error for Problem {}

/// What reading a Secret that `secret()` names found.
pub enum Read {
    /// Its keys, with their values.
    Found(BTreeMap<String, String>),
    /// It does not exist yet.
    Missing,
    /// It may not be read: why, naming it.
    NotAllowed(String),
}

/// Why a render with the Secrets it reads has no result.
pub enum Unread {
    /// The render's own problem.
    Problem(Problem),
    /// The Secret `name`, read at `place`, does not exist yet.
    Missing { place: String, name: String },
    /// The Secret read at `place` may not be read: `why`, naming it.
    NotAllowed { place: String, why: String },
    /// The render reads more than [`MAX_SECRETS`] Secrets.
    TooMany,
}

/// The most Secrets one manifest, or the outputs, read.
pub const MAX_SECRETS: usize = 32;

/// Runs `attempt`, a render, with the Secrets read so far: each Secret it
/// asks for is read with `read`, kept in `secrets`, and the render run again.
pub async fn with_secrets<T, E, F: Future<Output = Result<Read, E>>>(
    secrets: &mut Secrets,
    mut attempt: impl FnMut(&Secrets) -> Result<T, Problem>,
    mut read: impl FnMut(String) -> F,
) -> Result<Result<T, Unread>, E> {
    for _ in 0..=MAX_SECRETS {
        match attempt(secrets) {
            Ok(value) => return Ok(Ok(value)),
            Err(Problem::Secret { place, name }) => match read(name.clone()).await? {
                Read::Found(data) => {
                    secrets.insert(name, data);
                }
                Read::Missing => return Ok(Err(Unread::Missing { place, name })),
                Read::NotAllowed(why) => return Ok(Err(Unread::NotAllowed { place, why })),
            },
            Err(problem) => return Ok(Err(Unread::Problem(problem))),
        }
    }
    Ok(Err(Unread::TooMany))
}

/// Every manifest rendered at once, without a cluster.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The objects that rendered, in the order to apply them.
    pub objects: Vec<Rendered>,
    /// The manifests that did not, each with why.
    pub problems: Vec<Problem>,
}

/// The texts of errors that mean a key or field is not there.
const MISSING: [&str; 4] = [
    "key not found",
    "field not found",
    "no such key",
    "no such field",
];

impl Renderer {
    /// Checks the template and compiles its expressions.
    pub fn new(spec: &ResourceTemplateSpec) -> Result<Renderer, Rejection> {
        let checked = check::check(spec)?;
        let vars = check::environment(&checked.parameters, &spec.manifests)?;
        let reads = check::reads(spec)?;
        let mut manifests = Vec::new();
        for i in check::order(spec)? {
            let manifest = &spec.manifests[i];
            let within = at!["manifests", i];
            let for_each = check::for_each(&vars, manifest).map_err(|r| r.within(&within))?;
            let env = for_each.as_ref().map_or(&vars.env, |f| &f.env);
            let mut programs = BTreeMap::new();
            for found in check::manifest_expressions(manifest).map_err(|r| r.within(&within))? {
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    programs.entry(found.expr)
                {
                    let program = check::program(env, &found.place, entry.key())
                        .map_err(|r| r.at(found.at.clone()).within(&within))?;
                    entry.insert(program);
                }
            }
            let yields = manifest
                .yields
                .iter()
                .map(|y| FieldPath::parse(y))
                .collect::<Result<_, _>>()
                .map_err(|m| {
                    Rejection::new(check::reason::INVALID_MANIFEST, m).at(at![
                        "manifests",
                        i,
                        "yields"
                    ])
                })?;
            manifests.push(Compiled {
                id: manifest.id.clone(),
                template: manifest.template.clone(),
                programs,
                reads: reads[i].clone(),
                yields,
                for_each,
                secret: !manifest.inline_secrets.is_empty() || secrets::is_secret(manifest),
            });
        }
        let ready_when = match &spec.ready_when {
            None => None,
            Some(text) => {
                let expr = expressions(text)
                    .ok()
                    .and_then(|e| e.first().map(|e| (*e).to_owned()))
                    .unwrap_or_default();
                let program = check::program(&vars.env, "readyWhen", &expr)
                    .map_err(|r| r.at(at!["readyWhen"]))?;
                Some((expr, program))
            }
        };
        let ids: BTreeSet<&str> = spec.manifests.iter().map(|m| m.id.as_str()).collect();
        let mut outputs = Vec::new();
        for (key, text) in &spec.outputs {
            let place = format!("output {key:?}");
            let mut programs = BTreeMap::new();
            let mut reads = BTreeSet::new();
            let exprs = expressions(text).map_err(|m| {
                Rejection::new(check::reason::INVALID_EXPRESSION, format!("{place}: {m}"))
                    .at(at!["outputs", key])
            })?;
            for expr in exprs {
                reads.extend(roots(expr).into_iter().filter(|r| ids.contains(r.as_str())));
                let program = check::program(&vars.env, &place, expr)
                    .map_err(|r| r.at(at!["outputs", key]))?;
                programs.insert(expr.to_owned(), program);
            }
            outputs.push(Output {
                key: key.clone(),
                text: text.clone(),
                programs,
                reads,
            });
        }
        let provides = spec
            .provides
            .iter()
            .map(|p| ContractRef::parse(p))
            .collect::<Result<_, _>>()
            .map_err(|m| Rejection::new(check::reason::INVALID_CONTRACT, m).at(at!["provides"]))?;
        let tracer = secrets::Tracer::new(spec);
        let secret_reads = manifests
            .iter()
            .flat_map(|m| {
                m.programs
                    .keys()
                    .chain(m.for_each.iter().flat_map(|f| f.key_programs.keys()))
            })
            .chain(outputs.iter().flat_map(|o| o.programs.keys()))
            .chain(ready_when.iter().map(|(e, _)| e))
            .filter(|e| tracer.source(e).is_some())
            .cloned()
            .collect();
        Ok(Renderer {
            params: vars.params,
            resource: vars.resource,
            manifests,
            ready_when,
            outputs,
            provides,
            secret_reads,
        })
    }

    /// The contracts the template provides, in the order it lists them.
    pub fn provides(&self) -> &[ContractRef] {
        &self.provides
    }

    /// The manifest ids, in the order to apply them: each after the ones it
    /// reads.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.manifests.iter().map(|m| m.id.as_str())
    }

    /// The template's readiness expression, without its `${…}`.
    pub fn ready_when(&self) -> Option<&str> {
        self.ready_when.as_ref().map(|(e, _)| e.as_str())
    }

    /// The manifest ids the manifest `id` reads.
    pub fn reads(&self, id: &str) -> Option<&BTreeSet<String>> {
        self.manifest(id).map(|m| &m.reads)
    }

    fn manifest(&self, id: &str) -> Option<&Compiled> {
        self.manifests.iter().find(|m| m.id == id)
    }

    fn known(&self, id: &str) -> Result<&Compiled, Problem> {
        self.manifest(id).ok_or_else(|| Problem::Failed {
            place: format!("manifest {id:?}"),
            message: "the template has no such manifest".to_owned(),
        })
    }

    /// Whether the manifest `id` has `forEach`: other expressions see it as
    /// a map from key to object.
    pub fn has_for_each(&self, id: &str) -> bool {
        self.manifest(id).is_some_and(|m| m.for_each.is_some())
    }

    /// The keys of the objects the manifest `id` renders for `instance`, in
    /// order, or `None` for a manifest without `forEach`. They come from the
    /// instance alone, so they are known before anything is applied.
    pub fn keys(&self, id: &str, instance: &Value) -> Result<Option<Vec<String>>, Problem> {
        let manifest = self.known(id)?;
        let Some(for_each) = &manifest.for_each else {
            return Ok(None);
        };
        let place = format!("manifest {id:?}");
        let mut bindings = self.bindings(
            &place,
            instance,
            &BTreeSet::new(),
            |_| None,
            &Secrets::new(),
        )?;
        let items = self.items(manifest, for_each, &mut bindings)?;
        Ok(Some(items.into_iter().map(|(k, _)| k).collect()))
    }

    /// Renders the manifest `id` for `instance`, an object of the template's
    /// kind as JSON: its one object, or for a manifest with `forEach` one
    /// object per item, in the order of their keys. The manifests it reads
    /// come from `observed`, the objects as they exist, by id; one that is
    /// missing makes it wait.
    pub fn render_manifest(
        &self,
        id: &str,
        instance: &Value,
        observed: &BTreeMap<String, Value>,
    ) -> Result<Vec<Rendered>, Problem> {
        self.render_manifest_with(id, instance, observed, &Secrets::new())
    }

    /// Renders the manifest `id` as [`Renderer::render_manifest`] does,
    /// with the Secrets its expressions read with `secret()`.
    pub fn render_manifest_with(
        &self,
        id: &str,
        instance: &Value,
        observed: &BTreeMap<String, Value>,
        secrets: &Secrets,
    ) -> Result<Vec<Rendered>, Problem> {
        let manifest = self.known(id)?;
        self.render_compiled(manifest, instance, |id| observed.get(id), secrets)
    }

    /// Renders the outputs, by key, each to text, with the objects as they
    /// exist and the Secrets `secret()` reads. Call it once the instance is
    /// ready. A value that is not there yet makes it wait.
    pub fn outputs(
        &self,
        instance: &Value,
        observed: &BTreeMap<String, Value>,
        secrets: &Secrets,
    ) -> Result<BTreeMap<String, String>, Problem> {
        let mut out = BTreeMap::new();
        for output in &self.outputs {
            let place = format!("output {:?}", output.key);
            let bindings = self.bindings(
                &place,
                instance,
                &output.reads,
                |id| observed.get(id),
                secrets,
            )?;
            let value = self.fill_text(
                &output.programs,
                &output.reads,
                &output.text,
                &bindings,
                &place,
            )?;
            let text = match value {
                Value::String(s) => s,
                Value::Null => String::new(),
                v @ (Value::Number(_) | Value::Bool(_)) => v.to_string(),
                v => {
                    return Err(Problem::Failed {
                        place,
                        message: format!(
                            "gives {}; an output is text, a number or a bool",
                            shape(&v)
                        ),
                    });
                }
            };
            out.insert(output.key.clone(), text);
        }
        Ok(out)
    }

    /// Renders every manifest, in order. A manifest reads another's object
    /// from `observed` when it is there, else as this plan rendered it, so
    /// `${config.metadata.name}` renders before `config` exists but
    /// `${config.metadata.uid}` waits for it.
    pub fn render(&self, instance: &Value, observed: &BTreeMap<String, Value>) -> Plan {
        let mut plan = Plan {
            objects: Vec::new(),
            problems: Vec::new(),
        };
        let mut rendered_here = BTreeMap::new();
        let mut blocked = BTreeSet::new();
        for manifest in &self.manifests {
            let place = format!("manifest {:?}", manifest.id);
            if let Some(waits) = manifest.reads.iter().find(|r| blocked.contains(*r)) {
                plan.problems.push(Problem::Waiting {
                    place,
                    reference: waits.clone(),
                });
                blocked.insert(manifest.id.clone());
                continue;
            }
            let rendered = self.render_compiled(
                manifest,
                instance,
                |id| observed.get(id).or_else(|| rendered_here.get(id)),
                &Secrets::new(),
            );
            match rendered {
                Ok(objects) => {
                    rendered_here.insert(
                        manifest.id.clone(),
                        Self::as_read(manifest.for_each.is_some(), &objects),
                    );
                    plan.objects.extend(objects);
                }
                Err(problem) => {
                    plan.problems.push(problem);
                    blocked.insert(manifest.id.clone());
                }
            }
        }
        plan
    }

    /// Whether the instance is ready: its template's `readyWhen` over the
    /// objects as they exist, or `true` for a template without one. A value
    /// that is not there yet makes it wait.
    pub fn ready(
        &self,
        instance: &Value,
        observed: &BTreeMap<String, Value>,
    ) -> Result<bool, Problem> {
        let Some((expr, program)) = &self.ready_when else {
            return Ok(true);
        };
        let place = "readyWhen";
        let reads: BTreeSet<String> = roots(expr)
            .into_iter()
            .filter(|r| self.manifest(r).is_some())
            .collect();
        let bindings = self.bindings(
            place,
            instance,
            &reads,
            |id| observed.get(id),
            &Secrets::new(),
        )?;
        match self.eval(place, expr, program, &bindings, &reads)? {
            Cel::Bool(ready) => Ok(ready),
            _ => Err(Problem::Failed {
                place: place.to_owned(),
                message: format!("${{{expr}}} did not give a bool"),
            }),
        }
    }

    /// How other manifests read a manifest's objects: its one object, or
    /// for a manifest with `forEach` a map from each key to its object.
    fn as_read(for_each: bool, objects: &[Rendered]) -> Value {
        if for_each {
            Value::Object(
                objects
                    .iter()
                    .map(|o| (o.key.clone().unwrap_or_default(), o.object.clone()))
                    .collect(),
            )
        } else {
            objects.first().map_or(Value::Null, |o| o.object.clone())
        }
    }

    fn render_compiled<'a>(
        &self,
        manifest: &Compiled,
        instance: &Value,
        source: impl Fn(&str) -> Option<&'a Value>,
        secrets: &Secrets,
    ) -> Result<Vec<Rendered>, Problem> {
        let place = format!("manifest {:?}", manifest.id);
        let mut bindings = self.bindings(&place, instance, &manifest.reads, source, secrets)?;
        let Some(for_each) = &manifest.for_each else {
            return Ok(vec![self.render_one(manifest, &bindings, None)?]);
        };
        let items = self.items(manifest, for_each, &mut bindings)?;
        let mut out = Vec::new();
        for (key, item) in items {
            bindings.insert("each", item);
            out.push(self.render_one(manifest, &bindings, Some(key))?);
        }
        Ok(out)
    }

    fn render_one(
        &self,
        manifest: &Compiled,
        bindings: &Bindings,
        key: Option<String>,
    ) -> Result<Rendered, Problem> {
        let object = self.fill(manifest, &manifest.template, bindings, "")?;
        let named = object["metadata"]["name"]
            .as_str()
            .is_some_and(|n| !n.is_empty());
        if !named {
            let item = key
                .as_ref()
                .map_or_else(String::new, |k| format!(" of the item {k:?}"));
            return Err(Problem::Failed {
                place: format!("manifest {:?}", manifest.id),
                message: format!("the object{item} has no metadata.name"),
            });
        }
        Ok(Rendered {
            id: manifest.id.clone(),
            object,
            yields: manifest.yields.clone(),
            key,
            secret: manifest.secret,
        })
    }

    /// The items of a manifest with `forEach`, each with its key, in the
    /// order of their keys. A list the instance does not set has no items.
    fn items(
        &self,
        manifest: &Compiled,
        for_each: &ForEach,
        bindings: &mut Bindings,
    ) -> Result<Vec<(String, Cel)>, Problem> {
        let place = format!("manifest {:?} forEach", manifest.id);
        let failed = |message: String| Problem::Failed {
            place: place.clone(),
            message,
        };
        let missing = |e: &EvalError| MISSING.iter().any(|m| e.to_string().contains(m));
        let list = match for_each.list_program.eval(bindings) {
            Ok(Cel::List(items)) => items,
            Ok(Cel::Null) => Vec::new(),
            Ok(_) => {
                return Err(failed(format!(
                    "${{{}}} did not give a list",
                    for_each.list
                )));
            }
            // An absent list has no items; a failure past it, such as a
            // filter reading a field an item lacks, keeps the objects
            // rendered before.
            Err(e) if missing(&e) && absent(&for_each.source, bindings) => Vec::new(),
            Err(e) => return Err(failed(format!("${{{}}}: {e}", for_each.list))),
        };
        let key_place = format!("manifest {:?} key", manifest.id);
        let mut out: BTreeMap<String, Cel> = BTreeMap::new();
        for item in list {
            bindings.insert("each", item.clone());
            let key = self.fill_text(
                &for_each.key_programs,
                &BTreeSet::new(),
                &for_each.key,
                bindings,
                &key_place,
            )?;
            let key = match key {
                Value::String(k) if !k.is_empty() => k,
                other => {
                    return Err(Problem::Failed {
                        place: key_place,
                        message: format!(
                            "an item's key is {}, not a non-empty string",
                            shape(&other)
                        ),
                    });
                }
            };
            if out.insert(key.clone(), item).is_some() {
                return Err(Problem::Failed {
                    place: key_place,
                    message: format!(
                        "two items have the key {key:?}; each item needs a key of its own"
                    ),
                });
            }
        }
        Ok(out.into_iter().collect())
    }

    /// The variables for an expression at `place` that reads the manifests
    /// `reads`, each found by `source`.
    fn bindings<'a>(
        &self,
        place: &str,
        instance: &Value,
        reads: &BTreeSet<String>,
        source: impl Fn(&str) -> Option<&'a Value>,
        secrets: &Secrets,
    ) -> Result<Bindings, Problem> {
        let failed = |message: String| Problem::Failed {
            place: place.to_owned(),
            message,
        };
        let spec = instance
            .get("spec")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let params = Cel::from_json(&self.params, &spec)
            .map_err(|e| failed(format!("the instance's spec does not match: {e}")))?;
        let resource = Cel::from_json(&self.resource, instance)
            .map_err(|e| failed(format!("the instance does not match its kind: {e}")))?;
        let mut bindings = Bindings::new()
            .with("params", params)
            .with("resource", resource);
        for id in reads {
            let Some(object) = source(id) else {
                return Err(Problem::Waiting {
                    place: place.to_owned(),
                    reference: id.clone(),
                });
            };
            let secret = holds_secret(object);
            let value = Cel::from_json(&Type::Dyn, object).map_err(|e| {
                failed(if secret {
                    format!("the object of {id:?} cannot be read")
                } else {
                    format!("the object of {id:?} cannot be read: {e}")
                })
            })?;
            bindings.insert(id.clone(), value);
            if secret {
                bindings.mark_secret(id.clone());
            }
        }
        let keys = Type::Map(Box::new(Type::String), Box::new(Type::String));
        for (name, data) in secrets {
            let value = Cel::from_json(&keys, &serde_json::json!(data))
                .map_err(|e| failed(format!("the Secret {name} cannot be read: {e}")))?;
            bindings.insert_lookup(SECRET_FUNCTION, name.clone(), value);
        }
        Ok(bindings)
    }

    /// Whether `expr` may read a secret value: with `secret()`, from a
    /// Secret or a field a manifest lists under `inlineSecrets`, or from a
    /// value marked secret in `bindings`. It errs towards hiding.
    fn reads_secret(&self, expr: &str, bindings: &Bindings) -> bool {
        self.secret_reads.contains(expr)
            || is_call(expr, SECRET_FUNCTION)
            || roots(expr).iter().any(|r| bindings.is_secret(r))
    }

    fn eval(
        &self,
        place: &str,
        expr: &str,
        program: &Program,
        bindings: &Bindings,
        reads: &BTreeSet<String>,
    ) -> Result<Cel, Problem> {
        program.eval(bindings).map_err(|e| {
            if let EvalError::Lookup { function, key } = &e
                && function == SECRET_FUNCTION
            {
                return Problem::Secret {
                    place: place.to_owned(),
                    name: key.clone(),
                };
            }
            let message = e.to_string();
            let reads_manifest = roots(expr).iter().any(|r| reads.contains(r));
            if reads_manifest && MISSING.iter().any(|m| message.contains(m)) {
                Problem::Waiting {
                    place: place.to_owned(),
                    reference: expr.trim().to_owned(),
                }
            } else if self.reads_secret(expr, bindings) {
                Problem::Failed {
                    place: place.to_owned(),
                    message: format!("${{{expr}}} failed; {HIDDEN}"),
                }
            } else {
                Problem::Failed {
                    place: place.to_owned(),
                    message: format!("${{{expr}}}: {message}"),
                }
            }
        })
    }

    /// The value with every expression in it replaced, at `path` in the
    /// manifest.
    fn fill(
        &self,
        manifest: &Compiled,
        value: &Value,
        bindings: &Bindings,
        path: &str,
    ) -> Result<Value, Problem> {
        let at = |p: &str| {
            if p.is_empty() {
                format!("manifest {:?}", manifest.id)
            } else {
                format!("manifest {:?} at {p}", manifest.id)
            }
        };
        match value {
            Value::String(text) if text.contains("${") => {
                let place = at(path);
                self.fill_text(&manifest.programs, &manifest.reads, text, bindings, &place)
            }
            Value::Array(items) => items
                .iter()
                .enumerate()
                .map(|(i, item)| self.fill(manifest, item, bindings, &format!("{path}[{i}]")))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            Value::Object(map) => {
                let mut out = Map::new();
                for (key, item) in map {
                    let child = if path.is_empty() {
                        key.clone()
                    } else {
                        format!("{path}.{key}")
                    };
                    out.insert(key.clone(), self.fill(manifest, item, bindings, &child)?);
                }
                Ok(Value::Object(out))
            }
            other => Ok(other.clone()),
        }
    }

    fn fill_text(
        &self,
        programs: &BTreeMap<String, Program>,
        reads: &BTreeSet<String>,
        text: &str,
        bindings: &Bindings,
        place: &str,
    ) -> Result<Value, Problem> {
        let failed = |message: String| Problem::Failed {
            place: place.to_owned(),
            message,
        };
        let exprs = expressions(text).map_err(&failed)?;
        let mut values = Vec::new();
        for expr in &exprs {
            let program = programs
                .get(*expr)
                .ok_or_else(|| failed(format!("${{{expr}}} was not compiled")))?;
            let value = self.eval(place, expr, program, bindings, reads)?;
            let json = value.to_json().map_err(|e| {
                failed(if self.reads_secret(expr, bindings) {
                    format!("${{{expr}}} gave a value with no JSON form; {HIDDEN}")
                } else {
                    format!("${{{expr}}} gave a value with no JSON form: {e}")
                })
            })?;
            values.push(json);
        }
        if let ([expr], [value]) = (exprs.as_slice(), values.as_slice())
            && text.len() == expr.len() + 3
        {
            return Ok(value.clone());
        }
        let mut out = String::new();
        let mut rest = 0;
        for (expr, value) in exprs.iter().zip(values) {
            let body = expr.as_ptr() as usize - text.as_ptr() as usize;
            out.push_str(&text[rest..body - 2]);
            match value {
                Value::String(s) => out.push_str(&s),
                Value::Null => {}
                v @ (Value::Number(_) | Value::Bool(_)) => out.push_str(&v.to_string()),
                v => {
                    return Err(failed(format!(
                        "${{{expr}}} gives {}, which cannot be written into text; give the whole value its own field",
                        shape(&v)
                    )));
                }
            }
            rest = body + expr.len() + 1;
        }
        out.push_str(&text[rest..]);
        Ok(Value::String(out))
    }
}

/// Whether the list a `forEach` starts from is absent from the instance.
fn absent(source: &Source, bindings: &Bindings) -> bool {
    match source {
        Source::Itself => true,
        Source::Path(program) => match program.eval(bindings) {
            Ok(Cel::Null) => true,
            Ok(_) => false,
            Err(e) => MISSING.iter().any(|m| e.to_string().contains(m)),
        },
        Source::Unknown => false,
    }
}

/// Why a failed expression's message is missing.
const HIDDEN: &str = "the error is not shown because the expression reads a secret value";

/// Whether `object` is a Secret, or a map holding one.
fn holds_secret(object: &Value) -> bool {
    let is_secret = |v: &Value| v["apiVersion"] == "v1" && v["kind"] == "Secret";
    is_secret(object)
        || object
            .as_object()
            .is_some_and(|map| map.values().any(is_secret))
}

/// What kind of value `v` is, without showing it: a value may be secret.
fn shape(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "a list",
        Value::Object(_) => "a map",
        Value::String(_) => "text",
        Value::Number(_) => "a number",
        Value::Bool(_) => "a bool",
        Value::Null => "null",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn template(manifests: Value, ready_when: Option<&str>) -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Web", "plural": "webs", "version": "v1"},
            "templateVersion": "1.0.0",
            "parameters": {"type": "object", "properties": {
                "replicas": {"type": "integer"},
                "size": {"type": "string"},
                "labels": {"type": "object", "additionalProperties": {"type": "string"}},
            }},
            "manifests": manifests,
            "readyWhen": ready_when,
        }))
        .expect("a template")
    }

    fn web() -> ResourceTemplateSpec {
        template(
            json!([
                {"id": "app", "template": {
                    "apiVersion": "apps/v1", "kind": "Deployment",
                    "metadata": {"name": "${resource.metadata.name}", "labels": "${params.labels}"},
                    "spec": {
                        "replicas": "${params.replicas}",
                        "template": {"metadata": {"annotations": {
                            "config": "${config.metadata.name}",
                            "config-uid": "${config.metadata.uid}",
                        }}},
                    },
                }, "yields": ["spec.replicas"]},
                {"id": "config", "template": {
                    "apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "${resource.metadata.name}-config"},
                    "data": {"note": "${params.size} with ${params.replicas} replicas, ready: ${params.replicas > 1}"},
                }},
            ]),
            Some("${app.status.availableReplicas == params.replicas}"),
        )
    }

    fn instance() -> Value {
        json!({
            "apiVersion": "templates.example.com/v1", "kind": "Web",
            "metadata": {"name": "shop", "namespace": "prod", "uid": "u-1"},
            "spec": {"replicas": 2, "size": "large", "labels": {"team": "web", "tier": "front"}},
        })
    }

    fn observed(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    #[test]
    fn manifests_render_after_the_ones_they_read() {
        let renderer = Renderer::new(&web()).expect("a renderer");
        assert_eq!(renderer.ids().collect::<Vec<_>>(), ["config", "app"]);
        assert_eq!(
            renderer
                .reads("app")
                .map(|r| r.iter().cloned().collect::<Vec<_>>()),
            Some(vec!["config".to_owned()])
        );
    }

    #[test]
    fn a_whole_expression_keeps_its_type_and_text_gets_the_values_written_in() {
        let renderer = Renderer::new(&web()).expect("a renderer");
        let config = renderer
            .render_manifest("config", &instance(), &BTreeMap::new())
            .expect("rendered")
            .remove(0);
        assert_eq!(
            config.object,
            json!({
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "shop-config"},
                "data": {"note": "large with 2 replicas, ready: true"},
            })
        );
        let live = json!({"metadata": {"name": "shop-config", "uid": "c-1"}});
        let app = renderer
            .render_manifest("app", &instance(), &observed(&[("config", live)]))
            .expect("rendered")
            .remove(0);
        assert_eq!(app.object["spec"]["replicas"], json!(2));
        assert_eq!(
            app.object["metadata"]["labels"],
            json!({"team": "web", "tier": "front"})
        );
        assert_eq!(
            app.object["spec"]["template"]["metadata"]["annotations"],
            json!({"config": "shop-config", "config-uid": "c-1"})
        );
        assert_eq!(app.yields, [FieldPath::of(&["spec", "replicas"])]);
    }

    #[test]
    fn a_manifest_waits_for_the_object_it_reads_and_for_the_value() {
        let renderer = Renderer::new(&web()).expect("a renderer");
        let missing = renderer
            .render_manifest("app", &instance(), &BTreeMap::new())
            .expect_err("app waits for config");
        assert_eq!(
            missing,
            Problem::Waiting {
                place: "manifest \"app\"".into(),
                reference: "config".into()
            }
        );
        let no_uid = json!({"metadata": {"name": "shop-config"}});
        let waiting = renderer
            .render_manifest("app", &instance(), &observed(&[("config", no_uid)]))
            .expect_err("app waits for the uid");
        assert_eq!(
            waiting.to_string(),
            "manifest \"app\" at spec.template.metadata.annotations.config-uid waits for config.metadata.uid"
        );
    }

    #[test]
    fn a_plan_renders_names_ahead_but_waits_for_values_that_need_the_cluster() {
        let renderer = Renderer::new(&web()).expect("a renderer");
        let plan = renderer.render(&instance(), &BTreeMap::new());
        assert_eq!(
            plan.objects
                .iter()
                .map(|o| o.id.as_str())
                .collect::<Vec<_>>(),
            ["config"]
        );
        assert_eq!(
            plan.problems,
            [Problem::Waiting {
                place: "manifest \"app\" at spec.template.metadata.annotations.config-uid".into(),
                reference: "config.metadata.uid".into(),
            }]
        );
    }

    #[test]
    fn rendering_twice_gives_byte_identical_objects() {
        let live = observed(&[(
            "config",
            json!({"metadata": {"name": "shop-config", "uid": "c-1"}}),
        )]);
        let bytes = |renderer: &Renderer| {
            renderer
                .ids()
                .map(|id| {
                    let r = renderer
                        .render_manifest(id, &instance(), &live)
                        .expect("rendered")
                        .remove(0);
                    serde_json::to_vec(&r.object).expect("json")
                })
                .collect::<Vec<_>>()
        };
        let first = Renderer::new(&web()).expect("a renderer");
        let second = Renderer::new(&web()).expect("a renderer");
        let once = bytes(&first);
        assert_eq!(once, bytes(&first));
        assert_eq!(once, bytes(&second));
        let mut spec = web();
        spec.manifests.reverse();
        assert_eq!(once, bytes(&Renderer::new(&spec).expect("a renderer")));
    }

    #[test]
    fn readiness_comes_from_ready_when_and_waits_for_values() {
        let renderer = Renderer::new(&web()).expect("a renderer");
        let app = |status: Value| observed(&[("app", json!({"status": status}))]);
        assert_eq!(
            renderer.ready(&instance(), &app(json!({"availableReplicas": 2}))),
            Ok(true)
        );
        assert_eq!(
            renderer.ready(&instance(), &app(json!({"availableReplicas": 1}))),
            Ok(false)
        );
        assert_eq!(
            renderer.ready(&instance(), &app(json!({}))),
            Err(Problem::Waiting {
                place: "readyWhen".into(),
                reference: "app.status.availableReplicas == params.replicas".into(),
            })
        );
        let plain = Renderer::new(&template(json!([]), None)).expect("a renderer");
        assert_eq!(plain.ready(&instance(), &BTreeMap::new()), Ok(true));
    }

    #[test]
    fn a_failing_expression_or_an_object_without_a_name_fails_with_its_place() {
        let spec = template(
            json!([{"id": "config", "template": {
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "${resource.metadata.name}"},
                "data": {"ratio": "${string(10 / (params.replicas - 2))}"},
            }}]),
            None,
        );
        let renderer = Renderer::new(&spec).expect("a renderer");
        let problem = renderer
            .render_manifest("config", &instance(), &BTreeMap::new())
            .expect_err("division by zero");
        assert!(
            matches!(&problem, Problem::Failed { place, .. } if place == "manifest \"config\" at data.ratio"),
            "{problem}"
        );

        let spec = template(
            json!([{"id": "config", "template": {"apiVersion": "v1", "kind": "ConfigMap", "data": {"a": "b"}}}]),
            None,
        );
        let renderer = Renderer::new(&spec).expect("a renderer");
        let problem = renderer
            .render_manifest("config", &instance(), &BTreeMap::new())
            .expect_err("no name");
        assert!(
            problem.to_string().contains("no metadata.name"),
            "{problem}"
        );
    }

    #[test]
    fn a_list_written_into_text_fails() {
        let spec = template(
            json!([{"id": "config", "template": {
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "x-${params.labels}"},
            }}]),
            None,
        );
        let renderer = Renderer::new(&spec).expect("a renderer");
        let problem = renderer
            .render_manifest("config", &instance(), &BTreeMap::new())
            .expect_err("a map in text");
        assert!(
            problem.to_string().contains("cannot be written into text"),
            "{problem}"
        );
        assert!(!problem.to_string().contains("team"), "{problem}");
    }

    #[test]
    fn an_error_never_shows_the_contents_of_a_secret() {
        let spec = template(
            json!([
                {"id": "credentials", "template": {
                    "apiVersion": "v1", "kind": "Secret",
                    "metadata": {"name": "${resource.metadata.name}-credentials"},
                    "stringData": {"password": "hunter2"},
                }},
                {"id": "config", "template": {
                    "apiVersion": "v1", "kind": "Secret",
                    "metadata": {"name": "${resource.metadata.name}"},
                    "stringData": {
                        "all": "credentials=${credentials.data}",
                        "when": "${string(timestamp(credentials.data.password))}",
                    },
                }},
            ]),
            None,
        );
        let renderer = Renderer::new(&spec).expect("a renderer");
        let secret = json!({
            "apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": "shop-credentials"},
            "data": {"password": "aHVudGVyMg=="},
        });
        let problem = renderer
            .render_manifest("config", &instance(), &observed(&[("credentials", secret)]))
            .expect_err("a map in text, then a bad timestamp");
        let text = problem.to_string();
        assert!(text.contains("gives a map"), "{text}");
        assert!(!text.contains("aHVudGVyMg"), "{text}");

        let mut only_when = spec.clone();
        only_when.manifests[1].template["stringData"]
            .as_object_mut()
            .expect("stringData")
            .remove("all");
        let renderer = Renderer::new(&only_when).expect("a renderer");
        let secret = json!({
            "apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": "shop-credentials"},
            "data": {"password": "not-a-time"},
        });
        let problem = renderer
            .render_manifest("config", &instance(), &observed(&[("credentials", secret)]))
            .expect_err("not a timestamp");
        let text = problem.to_string();
        assert!(text.contains("is not shown"), "{text}");
        assert!(!text.contains("not-a-time"), "{text}");
    }

    fn topics() -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Queue", "plural": "queues", "version": "v1"},
            "templateVersion": "1.0.0",
            "parameters": {"type": "object", "properties": {
                "topics": {"type": "array", "maxItems": 5, "items": {
                    "type": "object",
                    "required": ["name"],
                    "properties": {"name": {"type": "string"}, "partitions": {"type": "integer"}},
                }},
            }},
            "manifests": [
                {"id": "index", "template": {
                    "apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "${resource.metadata.name}-index"},
                    "data": {
                        "orders": "${topics['orders'].metadata.name}",
                        "orders-uid": "${topics['orders'].metadata.uid}",
                        "count": "${string(size(topics))}",
                    },
                }},
                {"id": "topics", "forEach": "${params.topics}", "key": "${each.name}", "template": {
                    "apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "${resource.metadata.name}-${each.name}"},
                    "data": {"partitions": "${string(each.partitions)}", "queue": "${resource.metadata.name}"},
                }},
            ],
            "readyWhen": "${topics.all(k, has(topics[k].metadata.uid))}",
        }))
        .expect("a template")
    }

    fn queue(names: &[&str]) -> Value {
        let topics: Vec<Value> = names
            .iter()
            .enumerate()
            .map(|(i, n)| json!({"name": n, "partitions": i + 1}))
            .collect();
        json!({
            "apiVersion": "templates.example.com/v1", "kind": "Queue",
            "metadata": {"name": "shop", "namespace": "prod"},
            "spec": {"topics": topics},
        })
    }

    fn names(objects: &[Rendered]) -> Vec<(Option<&str>, &str)> {
        objects
            .iter()
            .map(|o| {
                (
                    o.key.as_deref(),
                    o.object["metadata"]["name"].as_str().unwrap_or_default(),
                )
            })
            .collect()
    }

    #[test]
    fn a_list_renders_one_object_per_item_identified_by_its_key() {
        let renderer = Renderer::new(&topics()).expect("a renderer");
        assert!(renderer.has_for_each("topics"));
        assert!(!renderer.has_for_each("index"));
        let objects = renderer
            .render_manifest(
                "topics",
                &queue(&["orders", "payments", "audit"]),
                &BTreeMap::new(),
            )
            .expect("rendered");
        assert_eq!(
            names(&objects),
            [
                (Some("audit"), "shop-audit"),
                (Some("orders"), "shop-orders"),
                (Some("payments"), "shop-payments"),
            ]
        );
        assert_eq!(
            objects[1].object["data"],
            json!({"partitions": "1", "queue": "shop"})
        );
        assert_eq!(
            renderer.keys("topics", &queue(&["orders", "payments"])),
            Ok(Some(vec!["orders".to_owned(), "payments".to_owned()]))
        );
        assert_eq!(renderer.keys("index", &queue(&["orders"])), Ok(None));
    }

    #[test]
    fn the_order_of_the_items_changes_nothing() {
        let renderer = Renderer::new(&topics()).expect("a renderer");
        let first = renderer.render(&queue(&["orders", "payments", "audit"]), &BTreeMap::new());
        let mut reordered = queue(&["audit", "orders", "payments"]);
        // The same items, each with its own partitions, in another order.
        reordered["spec"]["topics"] = json!([
            {"name": "audit", "partitions": 3},
            {"name": "orders", "partitions": 1},
            {"name": "payments", "partitions": 2},
        ]);
        assert_eq!(renderer.render(&reordered, &BTreeMap::new()), first);
        let fewer = renderer.render(&queue(&["orders", "audit"]), &BTreeMap::new());
        assert_eq!(
            names(&fewer.objects),
            [
                (Some("audit"), "shop-audit"),
                (Some("orders"), "shop-orders")
            ]
        );
    }

    #[test]
    fn another_manifest_reads_an_item_by_its_key() {
        let renderer = Renderer::new(&topics()).expect("a renderer");
        assert_eq!(renderer.ids().collect::<Vec<_>>(), ["topics", "index"]);
        let instance = queue(&["orders", "payments"]);
        let plan = renderer.render(&instance, &BTreeMap::new());
        assert_eq!(
            plan.problems,
            [Problem::Waiting {
                place: "manifest \"index\" at data.orders-uid".into(),
                reference: "topics['orders'].metadata.uid".into(),
            }]
        );
        let live = json!({
            "orders": {"metadata": {"name": "shop-orders", "uid": "u-orders"}},
            "payments": {"metadata": {"name": "shop-payments", "uid": "u-payments"}},
        });
        let index = renderer
            .render_manifest("index", &instance, &observed(&[("topics", live.clone())]))
            .expect("rendered")
            .remove(0);
        assert_eq!(
            index.object["data"],
            json!({"orders": "shop-orders", "orders-uid": "u-orders", "count": "2"})
        );
        assert_eq!(
            renderer.ready(&instance, &observed(&[("topics", live)])),
            Ok(true)
        );

        let without = queue(&["payments"]);
        let waiting = renderer
            .render_manifest(
                "index",
                &without,
                &observed(&[("topics", json!({"payments": {"metadata": {"name": "p"}}}))]),
            )
            .expect_err("no item has the key orders");
        assert!(matches!(waiting, Problem::Waiting { .. }), "{waiting}");
    }

    #[test]
    fn keys_must_be_unique_and_an_absent_list_has_no_items() {
        let renderer = Renderer::new(&topics()).expect("a renderer");
        let twice = renderer
            .render_manifest("topics", &queue(&["orders", "orders"]), &BTreeMap::new())
            .expect_err("two items with one key");
        assert_eq!(
            twice.to_string(),
            "manifest \"topics\" key: two items have the key \"orders\"; each item needs a key of its own"
        );
        let mut none = queue(&[]);
        none["spec"] = json!({});
        assert_eq!(
            renderer.render_manifest("topics", &none, &BTreeMap::new()),
            Ok(Vec::new())
        );
        assert_eq!(renderer.keys("topics", &none), Ok(Some(Vec::new())));
    }

    fn provider() -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Db", "plural": "dbs", "version": "v1"},
            "templateVersion": "1.0.0",
            "manifests": [{"id": "server", "template": {
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "${resource.metadata.name}"},
                "data": {"port": "5432"},
            }}],
            "provides": ["toy/v1"],
            "outputs": {
                "host": "${resource.metadata.name}.example",
                "port": "${int(server.data.port)}",
                "uri": "toy://${secret(server.metadata.name + '-app').username}:${secret(server.metadata.name + '-app').password}@${resource.metadata.name}",
                "tls": "${false}",
            },
        }))
        .expect("a template")
    }

    #[test]
    fn outputs_render_to_text_with_the_secrets_they_read() {
        let renderer = Renderer::new(&provider()).expect("a renderer");
        assert_eq!(renderer.provides()[0].to_string(), "toy/v1");
        assert_eq!(
            secrets::reading_secrets(&provider())
                .iter()
                .collect::<Vec<_>>(),
            ["uri"]
        );
        let shop = json!({"metadata": {"name": "shop", "namespace": "prod"}, "spec": {}});
        let live = observed(&[(
            "server",
            json!({"metadata": {"name": "shop"}, "data": {"port": "5432"}}),
        )]);
        assert_eq!(
            renderer.outputs(&shop, &BTreeMap::new(), &Secrets::new()),
            Err(Problem::Waiting {
                place: "output \"port\"".into(),
                reference: "server".into()
            })
        );
        assert_eq!(
            renderer.outputs(&shop, &live, &Secrets::new()),
            Err(Problem::Secret {
                place: "output \"uri\"".into(),
                name: "shop-app".into()
            })
        );
        let secrets: Secrets = [(
            "shop-app".to_owned(),
            [("username", "app"), ("password", "s3cret")]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        )]
        .into();
        let outputs = renderer.outputs(&shop, &live, &secrets).expect("outputs");
        assert_eq!(
            outputs,
            [
                ("host", "shop.example"),
                ("port", "5432"),
                ("tls", "false"),
                ("uri", "toy://app:s3cret@shop"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
        );
    }

    #[test]
    fn a_failing_output_never_shows_a_value() {
        let mut spec = provider();
        spec.outputs
            .insert("all".into(), "keys: ${secret('shop-app')}".into());
        let renderer = Renderer::new(&spec).expect("a renderer");
        let shop = json!({"metadata": {"name": "shop", "namespace": "prod"}, "spec": {}});
        let live = observed(&[(
            "server",
            json!({"metadata": {"name": "shop"}, "data": {"port": "1"}}),
        )]);
        let secrets: Secrets = [(
            "shop-app".to_owned(),
            [
                ("username".to_owned(), "app".to_owned()),
                ("password".to_owned(), "s3cret".to_owned()),
            ]
            .into(),
        )]
        .into();
        let problem = renderer
            .outputs(&shop, &live, &secrets)
            .expect_err("a map in text");
        assert!(problem.to_string().contains("gives a map"), "{problem}");
        assert!(!problem.to_string().contains("s3cret"), "{problem}");

        // The evaluator's own message may quote what it read.
        let mut spec = provider();
        spec.outputs.insert(
            "when".into(),
            "${string(timestamp(secret('shop-app').password))}".into(),
        );
        let renderer = Renderer::new(&spec).expect("a renderer");
        let problem = renderer
            .outputs(&shop, &live, &secrets)
            .expect_err("not a timestamp");
        assert!(problem.to_string().contains("is not shown"), "{problem}");
        assert!(!problem.to_string().contains("s3cret"), "{problem}");
    }

    #[test]
    fn a_list_that_fails_past_its_source_is_an_error_not_an_empty_list() {
        let mut spec = topics();
        spec.manifests[1].for_each = Some("${params.topics.filter(t, t.partitions > 1)}".into());
        let renderer = Renderer::new(&spec).expect("a renderer");
        let mut lacking = queue(&["orders"]);
        lacking["spec"]["topics"] = json!([{"name": "orders"}]);
        let problem = renderer
            .keys("topics", &lacking)
            .expect_err("an item lacks the field the filter reads");
        assert!(
            matches!(&problem, Problem::Failed { place, .. } if place == "manifest \"topics\" forEach"),
            "{problem}"
        );
        assert!(
            renderer
                .render_manifest("topics", &lacking, &BTreeMap::new())
                .is_err()
        );
        let mut none = queue(&[]);
        none["spec"] = json!({});
        assert_eq!(renderer.keys("topics", &none), Ok(Some(Vec::new())));
    }
}
