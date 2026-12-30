//! Rendering: an instance of a template's kind, and the objects of its
//! manifests that already exist, in; the objects to apply out, in the order
//! their references ask.
//!
//! A string holding one expression, `${…}` and nothing else, becomes the
//! expression's value with its type, so `replicas: ${params.replicas}` is a
//! number; one that gives `optional.none()` leaves its field, or its list
//! item, out. Expressions inside other text are written into it. Expressions
//! see the instance's parameters as `params`, the instance as `resource`,
//! what fills its slots as `deps`, which the caller passes in, what its
//! reference parameters name as `refs`, which the caller passes in with
//! `deps` (see [`crate::refs`]), and each manifest's object by its id. `expand(map)` expands the `${{ … }}` in a map's values with the
//! outputs in `deps`, and `digest(x)` hashes a value (see
//! [`crate::mapping`]). A manifest with `forEach` renders one
//! object per item of its list, or per entry of a list slot, each with
//! `each` bound to the item and identified by its `key`; other manifests
//! see it as a map from key to object. A manifest with `includeWhen`
//! renders nothing while its condition does not hold. A secret parameter's
//! value is in `params` once the caller put it in the instance's spec with
//! [`SecretParameters::fill`], and never in `resource`. `secret(name)` reads the keys of a Secret, which the caller
//! looks up and passes in: an expression that reads one it was not given
//! stops with [`Problem::Secret`]. `randomString(n)` gives n random letters
//! and digits, from the operating system's secure source of randomness or,
//! for a render that must be repeatable, a fixed placeholder
//! ([`Renderer::with_placeholder_random`]). A field it fills is yielded:
//! drawn when the object is created and kept on every later apply. A
//! Secret's `stringData` is written into `data`, as the API server keeps
//! it. Apart from random values, rendering is deterministic: the same
//! template, instance, objects and Secrets give byte-identical output, and
//! the order of a list's items changes nothing.
//!
//! The outputs render once the instance is ready, each to text; the
//! template's own conditions render whenever the instance renders, each to
//! a message. No error
//! shows a value an expression gave, only what kind of value it was, and an
//! expression that may read a secret value fails without the evaluator's
//! message, which may quote what it read: so no secret value reaches a
//! status or a log.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use appbahn_api::{ContractRef, ResourceTemplateSpec};
use appbahn_cel::{Bindings, EvalError, Program, Random, Type, Value as Cel};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value};

use crate::check;
use crate::expr::{self, expressions, is_call, roots};
use crate::mapping::{self, EXPAND_FUNCTION};
use crate::parameters::SecretParameters;
use crate::path::{FieldPath, at};
use crate::refs::{self, REFS};
use crate::rejection::{Rejection, reason};
use crate::scope::{self, ForEach, OUTPUTS_FROM, Source};
use crate::secrets::{self, SECRET_FUNCTION};
use crate::slots::DEPS;

/// The Secrets `secret()` reads, by name: each its keys, with their values.
pub type Secrets = BTreeMap<String, BTreeMap<String, String>>;

/// The characters `randomString()` draws from.
const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// `n` characters of [`ALPHABET`], each drawn uniformly from the operating
/// system's secure source of randomness.
pub fn secure_random(n: usize) -> String {
    // The largest multiple of the alphabet's size a byte holds: a byte past
    // it is drawn again, so every character is as likely.
    let limit = 256 - 256 % ALPHABET.len();
    let mut out = String::with_capacity(n);
    let mut bytes = [0u8; 64];
    while out.len() < n {
        getrandom::fill(&mut bytes).expect("the operating system gives random bytes");
        for &b in &bytes {
            if usize::from(b) < limit && out.len() < n {
                out.push(char::from(ALPHABET[usize::from(b) % ALPHABET.len()]));
            }
        }
    }
    out
}

/// A template, checked and compiled, ready to render instances.
pub struct Renderer {
    params: Type,
    resource: Type,
    deps: Type,
    /// The template's own conditions, by type: each its expression and
    /// program.
    conditions: BTreeMap<String, (String, Program)>,
    /// In the order to apply them.
    manifests: Vec<Compiled>,
    ready_when: Option<(String, Program)>,
    outputs: Vec<Output>,
    /// The outputs the template cannot list: one expression giving a map.
    outputs_from: Option<Output>,
    provides: Vec<ContractRef>,
    /// The expressions that read a secret value, by their text.
    secret_reads: BTreeSet<String>,
    /// Where `randomString()` draws from.
    random: Random,
    /// The secret parameters, whose values the caller puts in the instance
    /// with [`SecretParameters::fill`].
    secret_parameters: SecretParameters,
}

/// One output, compiled.
struct Output {
    key: String,
    text: String,
    programs: BTreeMap<String, Program>,
    /// The manifest ids its expressions read.
    reads: BTreeSet<String>,
    /// What its expressions wait for when a value is not there yet.
    waits: BTreeSet<String>,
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
    /// What its expressions wait for when a value is not there yet: the
    /// manifests it reads, `deps`, and `each` for the entries of a slot.
    waits: BTreeSet<String>,
    /// Its own yields and the fields random values fill, as the object
    /// has them.
    yields: Vec<FieldPath>,
    /// The keys of a Secret's `stringData` random values fill, which are
    /// written into its `data`.
    random_string_data: Vec<String>,
    for_each: Option<ForEach>,
    /// Its `includeWhen`, without its `${…}`, and its program.
    include_when: Option<(String, Program)>,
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
/// asks for, `name` or `<namespace>/<name>`, is read by its name with
/// `read`, kept in `secrets`, and the render run again. Only the Secrets of
/// `namespace`, the instance's, may be read.
pub async fn with_secrets<T, E, F: Future<Output = Result<Read, E>>>(
    secrets: &mut Secrets,
    namespace: &str,
    mut attempt: impl FnMut(&Secrets) -> Result<T, Problem>,
    mut read: impl FnMut(String) -> F,
) -> Result<Result<T, Unread>, E> {
    for _ in 0..=MAX_SECRETS {
        match attempt(secrets) {
            Ok(value) => return Ok(Ok(value)),
            Err(Problem::Secret { place, name }) => {
                let found = match name.split_once('/') {
                    Some((other, bare)) if other != namespace => Read::NotAllowed(format!(
                        "the Secret {bare} in the namespace {other}; nothing outside the instance's namespace, {namespace}, may be read"
                    )),
                    split => read(split.map_or(name.as_str(), |(_, bare)| bare).to_owned()).await?,
                };
                match found {
                    Read::Found(data) => {
                        secrets.insert(name, data);
                    }
                    Read::Missing => return Ok(Err(Unread::Missing { place, name })),
                    Read::NotAllowed(why) => return Ok(Err(Unread::NotAllowed { place, why })),
                }
            }
            Err(problem) => return Ok(Err(Unread::Problem(problem))),
        }
    }
    Ok(Err(Unread::TooMany))
}

/// What an instance applied so far, which decides the Secrets its
/// expressions may read with `secret()`: one it rendered itself, or one an
/// object it applied owns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// The uids of the objects applied.
    pub owners: BTreeSet<String>,
    /// The names of the Secrets rendered.
    pub rendered: BTreeSet<String>,
}

impl Applied {
    /// Notes an object as the API server has it once applied.
    pub fn note(&mut self, live: &Value) {
        if let Some(uid) = live["metadata"]["uid"].as_str() {
            self.owners.insert(uid.to_owned());
        }
        if live["apiVersion"] == "v1"
            && live["kind"] == "Secret"
            && let Some(name) = live["metadata"]["name"].as_str()
        {
            self.rendered.insert(name.to_owned());
        }
    }

    /// Why the Secret `name`, whose owners have the uids `owned_by`, may not
    /// be read, if it may not.
    pub fn refusal<'a>(
        &self,
        name: &str,
        mut owned_by: impl Iterator<Item = &'a str>,
    ) -> Option<String> {
        let owned = self.rendered.contains(name) || owned_by.any(|uid| self.owners.contains(uid));
        (!owned).then(|| format!("the Secret {name}, which no object the instance renders owns"))
    }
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
        let vars = scope::environment(&checked.parameters, spec)?;
        let reads = expr::reads(spec)?;
        let mut manifests = Vec::new();
        for i in expr::order(spec)? {
            let manifest = &spec.manifests[i];
            let within = at!["manifests", i];
            let for_each = scope::for_each(&vars, manifest).map_err(|r| r.within(&within))?;
            let include_when = scope::include_when(&vars, manifest)
                .map_err(|r| r.within(&within))?
                .map(|program| {
                    let text = manifest.include_when.as_deref().unwrap_or_default().trim();
                    let expr = text
                        .strip_prefix("${")
                        .and_then(|t| t.strip_suffix('}'))
                        .unwrap_or(text);
                    (expr.to_owned(), program)
                });
            let env = for_each.as_ref().map_or(&vars.env, |f| &f.env);
            let mut programs = BTreeMap::new();
            for found in expr::manifest_expressions(manifest).map_err(|r| r.within(&within))? {
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    programs.entry(found.expr)
                {
                    let program = expr::program(env, &found.place, entry.key())
                        .map_err(|r| r.at(found.at.clone()).within(&within))?;
                    entry.insert(program);
                }
            }
            let mut yields: Vec<FieldPath> = manifest
                .yields
                .iter()
                .map(|y| FieldPath::parse(y))
                .collect::<Result<_, _>>()
                .map_err(|m| {
                    Rejection::new(reason::INVALID_MANIFEST, m).at(at!["manifests", i, "yields"])
                })?;
            let is_secret = secrets::is_secret(manifest);
            let mut random_string_data = Vec::new();
            for field in scope::random_fields(manifest).map_err(|r| r.within(&within))? {
                let field = match field.segments() {
                    [data, key] if is_secret && data == "stringData" => {
                        random_string_data.push(key.clone());
                        FieldPath::of(&["data", key])
                    }
                    _ => field,
                };
                if !yields.contains(&field) {
                    yields.push(field);
                }
            }
            let mut waits = waits(&reads[i]);
            if scope::slot_of(manifest).is_some() {
                waits.insert("each".to_owned());
            }
            manifests.push(Compiled {
                id: manifest.id.clone(),
                template: manifest.template.clone(),
                programs,
                reads: reads[i].clone(),
                waits,
                yields,
                random_string_data,
                for_each,
                include_when,
                secret: !manifest.inline_secrets.is_empty() || is_secret,
            });
        }
        let ready_when = match &spec.ready_when {
            None => None,
            Some(text) => {
                let expr = expressions(text)
                    .ok()
                    .and_then(|e| e.first().map(|e| (*e).to_owned()))
                    .unwrap_or_default();
                let program = expr::program(&vars.env, "readyWhen", &expr)
                    .map_err(|r| r.at(at!["readyWhen"]))?;
                Some((expr, program))
            }
        };
        let ids: BTreeSet<&str> = spec.manifests.iter().map(|m| m.id.as_str()).collect();
        let compile_output = |key: &str, place: &str, text: &str, at: Vec<crate::path::Step>| {
            let mut programs = BTreeMap::new();
            let mut reads = BTreeSet::new();
            let exprs = expressions(text).map_err(|m| {
                Rejection::new(reason::INVALID_EXPRESSION, format!("{place}: {m}")).at(at.clone())
            })?;
            for expr in exprs {
                reads.extend(roots(expr).into_iter().filter(|r| ids.contains(r.as_str())));
                let program =
                    expr::program(&vars.env, place, expr).map_err(|r| r.at(at.clone()))?;
                programs.insert(expr.to_owned(), program);
            }
            let waits = waits(&reads);
            Ok::<_, Rejection>(Output {
                key: key.to_owned(),
                text: text.to_owned(),
                programs,
                reads,
                waits,
            })
        };
        let mut outputs = Vec::new();
        for (key, text) in &spec.outputs {
            let place = format!("output {key:?}");
            outputs.push(compile_output(key, &place, text, at!["outputs", key])?);
        }
        let outputs_from = match &spec.outputs_from {
            None => None,
            Some(text) => Some(compile_output(
                OUTPUTS_FROM,
                OUTPUTS_FROM,
                text,
                at![OUTPUTS_FROM],
            )?),
        };
        let provides = spec
            .provides
            .iter()
            .map(|p| ContractRef::parse(p))
            .collect::<Result<_, _>>()
            .map_err(|m| Rejection::new(reason::INVALID_CONTRACT, m).at(at!["provides"]))?;
        let mut conditions = BTreeMap::new();
        for (type_, text) in &spec.conditions {
            let expr = expressions(text)
                .ok()
                .and_then(|e| e.first().map(|e| (*e).to_owned()))
                .unwrap_or_default();
            let program = expr::program(&vars.env, &format!("condition {type_:?}"), &expr)
                .map_err(|r| r.at(at!["conditions", type_]))?;
            conditions.insert(type_.clone(), (expr, program));
        }
        let tracer = secrets::Tracer::new(spec);
        let secret_reads = manifests
            .iter()
            .flat_map(|m| {
                m.programs
                    .keys()
                    .chain(m.for_each.iter().flat_map(|f| f.key_programs.keys()))
            })
            .chain(
                outputs
                    .iter()
                    .chain(&outputs_from)
                    .flat_map(|o| o.programs.keys()),
            )
            .chain(ready_when.iter().map(|(e, _)| e))
            .filter(|e| tracer.source(e).is_some())
            .cloned()
            .collect();
        Ok(Renderer {
            params: vars.params,
            resource: vars.resource,
            deps: vars.deps,
            conditions,
            manifests,
            ready_when,
            outputs,
            outputs_from,
            provides,
            secret_reads,
            random: Arc::new(secure_random),
            secret_parameters: SecretParameters::new(&checked.parameters)?,
        })
    }

    /// This renderer with `randomString(n)` giving `x` n times in place of
    /// random characters, so the same input renders the same output.
    #[must_use]
    pub fn with_placeholder_random(mut self) -> Renderer {
        self.random = Arc::new(|n| "x".repeat(n));
        self
    }

    /// The template's secret parameters: an instance renders with their
    /// values once [`SecretParameters::fill`] put them in its spec.
    pub fn secret_parameters(&self) -> &SecretParameters {
        &self.secret_parameters
    }

    /// Whether the template has outputs.
    pub fn has_outputs(&self) -> bool {
        !self.outputs.is_empty() || self.outputs_from.is_some()
    }

    /// Whether `key` is an output `outputsFrom` gave, which is secret, and
    /// not one the template lists.
    pub fn is_unlisted_output(&self, key: &str) -> bool {
        self.outputs_from.is_some() && !self.outputs.iter().any(|o| o.key == key)
    }

    /// The types of the template's own conditions.
    pub fn condition_types(&self) -> impl Iterator<Item = &str> {
        self.conditions.keys().map(String::as_str)
    }

    /// Renders the template's own conditions, by type, each to its message,
    /// over the objects as they exist: an empty message when the condition
    /// does not hold. A value that is not there yet makes one wait.
    pub fn conditions(
        &self,
        instance: &Value,
        deps: &Value,
        observed: &BTreeMap<String, Value>,
    ) -> BTreeMap<String, Result<String, Problem>> {
        self.conditions
            .iter()
            .map(|(type_, (expr, program))| {
                let place = format!("condition {type_:?}");
                let message = self.condition(&place, expr, program, instance, deps, observed);
                (type_.clone(), message)
            })
            .collect()
    }

    fn condition(
        &self,
        place: &str,
        expr: &str,
        program: &Program,
        instance: &Value,
        deps: &Value,
        observed: &BTreeMap<String, Value>,
    ) -> Result<String, Problem> {
        match self.evaluate(place, expr, program, instance, deps, observed)? {
            Cel::String(message) => Ok(message),
            Cel::Null => Ok(String::new()),
            _ => Err(Problem::Failed {
                place: place.to_owned(),
                message: format!("${{{expr}}} did not give a string"),
            }),
        }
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
    /// instance alone, and for a list slot from the entries it names, so
    /// they are known before anything is applied.
    pub fn keys(
        &self,
        id: &str,
        instance: &Value,
        deps: &Value,
    ) -> Result<Option<Vec<String>>, Problem> {
        let manifest = self.known(id)?;
        let Some(for_each) = &manifest.for_each else {
            return Ok(None);
        };
        if !self.included_compiled(manifest, instance, deps)? {
            return Ok(Some(Vec::new()));
        }
        let place = format!("manifest {id:?}");
        let mut bindings = self.bindings(
            &place,
            instance,
            deps,
            &BTreeSet::new(),
            |_| None,
            &Secrets::new(),
        )?;
        let items = self.items(manifest, for_each, &mut bindings)?;
        Ok(Some(items.into_iter().map(|(k, _)| k).collect()))
    }

    /// Whether the manifest `id` renders anything for `instance`, with
    /// `deps`: `false` while its `includeWhen` does not hold, `true` for a
    /// manifest without one.
    pub fn included(&self, id: &str, instance: &Value, deps: &Value) -> Result<bool, Problem> {
        let manifest = self.known(id)?;
        self.included_compiled(manifest, instance, deps)
    }

    fn included_compiled(
        &self,
        manifest: &Compiled,
        instance: &Value,
        deps: &Value,
    ) -> Result<bool, Problem> {
        let Some((expr, program)) = &manifest.include_when else {
            return Ok(true);
        };
        let place = format!("manifest {:?} includeWhen", manifest.id);
        let bindings = self.bindings(
            &place,
            instance,
            deps,
            &BTreeSet::new(),
            |_| None,
            &Secrets::new(),
        )?;
        match self.eval(&place, expr, program, &bindings, &waits(&BTreeSet::new()))? {
            Cel::Bool(included) => Ok(included),
            _ => Err(Problem::Failed {
                place,
                message: format!("${{{expr}}} did not give a bool"),
            }),
        }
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
        self.render_manifest_with(id, instance, &Value::Null, observed, &Secrets::new())
    }

    /// Renders the manifest `id` as [`Renderer::render_manifest`] does,
    /// with `deps`, what fills the instance's slots, and the Secrets its
    /// expressions read with `secret()`.
    pub fn render_manifest_with(
        &self,
        id: &str,
        instance: &Value,
        deps: &Value,
        observed: &BTreeMap<String, Value>,
        secrets: &Secrets,
    ) -> Result<Vec<Rendered>, Problem> {
        let manifest = self.known(id)?;
        self.render_compiled(manifest, instance, deps, |id| observed.get(id), secrets)
    }

    /// Renders the outputs, by key, each to text, with `deps`, the objects
    /// as they exist and the Secrets `secret()` reads. Call it once the
    /// instance is ready. A value that is not there yet makes it wait.
    pub fn outputs(
        &self,
        instance: &Value,
        deps: &Value,
        observed: &BTreeMap<String, Value>,
        secrets: &Secrets,
    ) -> Result<BTreeMap<String, String>, Problem> {
        let mut out = BTreeMap::new();
        for output in &self.outputs {
            let place = format!("output {:?}", output.key);
            let bindings = self.bindings(
                &place,
                instance,
                deps,
                &output.reads,
                |id| observed.get(id),
                secrets,
            )?;
            let value = self
                .fill_text(
                    &output.programs,
                    &output.waits,
                    &output.text,
                    &bindings,
                    &place,
                )?
                .unwrap_or(Value::Null);
            let text = as_text(value).map_err(|v| Problem::Failed {
                place,
                message: format!("gives {}; an output is text, a number or a bool", shape(&v)),
            })?;
            out.insert(output.key.clone(), text);
        }
        if let Some(from) = &self.outputs_from {
            let bindings = self.bindings(
                OUTPUTS_FROM,
                instance,
                deps,
                &from.reads,
                |id| observed.get(id),
                secrets,
            )?;
            let value = self
                .fill_text(
                    &from.programs,
                    &from.waits,
                    &from.text,
                    &bindings,
                    OUTPUTS_FROM,
                )?
                .unwrap_or(Value::Null);
            let failed = |message: String| Problem::Failed {
                place: OUTPUTS_FROM.to_owned(),
                message,
            };
            let entries = match value {
                Value::Object(entries) => entries,
                Value::Null => Map::new(),
                v => return Err(failed(format!("gives {}, not a map", shape(&v)))),
            };
            for (key, value) in entries {
                if let Some(why) = unlisted_key_fault(&key, &out) {
                    return Err(failed(format!("gives the key {key:?}, {why}")));
                }
                let text = as_text(value).map_err(|v| {
                    failed(format!(
                        "gives {} for the key {key:?}; an output is text, a number or a bool",
                        shape(&v)
                    ))
                })?;
                out.insert(key, text);
            }
        }
        Ok(out)
    }

    /// Renders every manifest, in order. A manifest reads another's object
    /// from `observed` when it is there, else as this plan rendered it, so
    /// `${config.metadata.name}` renders before `config` exists but
    /// `${config.metadata.uid}` waits for it.
    pub fn render(
        &self,
        instance: &Value,
        deps: &Value,
        observed: &BTreeMap<String, Value>,
    ) -> Plan {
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
                deps,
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
        deps: &Value,
        observed: &BTreeMap<String, Value>,
    ) -> Result<bool, Problem> {
        let Some((expr, program)) = &self.ready_when else {
            return Ok(true);
        };
        let place = "readyWhen";
        match self.evaluate(place, expr, program, instance, deps, observed)? {
            Cel::Bool(ready) => Ok(ready),
            _ => Err(Problem::Failed {
                place: place.to_owned(),
                message: format!("${{{expr}}} did not give a bool"),
            }),
        }
    }

    /// The value of `expr`, which reads the manifests it names from
    /// `observed`.
    fn evaluate(
        &self,
        place: &str,
        expr: &str,
        program: &Program,
        instance: &Value,
        deps: &Value,
        observed: &BTreeMap<String, Value>,
    ) -> Result<Cel, Problem> {
        let reads: BTreeSet<String> = roots(expr)
            .into_iter()
            .filter(|r| self.manifest(r).is_some())
            .collect();
        let bindings = self.bindings(
            place,
            instance,
            deps,
            &reads,
            |id| observed.get(id),
            &Secrets::new(),
        )?;
        self.eval(place, expr, program, &bindings, &waits(&reads))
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
        deps: &Value,
        source: impl Fn(&str) -> Option<&'a Value>,
        secrets: &Secrets,
    ) -> Result<Vec<Rendered>, Problem> {
        if !self.included_compiled(manifest, instance, deps)? {
            return Ok(Vec::new());
        }
        let place = format!("manifest {:?}", manifest.id);
        let mut bindings =
            self.bindings(&place, instance, deps, &manifest.reads, source, secrets)?;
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
        let mut object = self
            .fill(manifest, &manifest.template, bindings, "")?
            .unwrap_or(Value::Null);
        // A Secret's stringData goes into its data, as the API server keeps
        // it, so a key the template stops rendering leaves the Secret.
        let keys: Vec<String> = if is_secret_object(&object) {
            object["stringData"]
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default()
        } else {
            manifest.random_string_data.clone()
        };
        into_data(&mut object, &keys);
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
    /// order of their keys: a list's items, or a list slot's entries. A
    /// list the instance does not set has no items.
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
        let list = match for_each
            .list_program
            .eval_with_random(bindings, &self.random)
        {
            Ok(Cel::List(items)) => items,
            // A list slot's entries, by name.
            Ok(Cel::Map(entries)) => entries.into_values().collect(),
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
            let key = self
                .fill_text(
                    &for_each.key_programs,
                    &BTreeSet::new(),
                    &for_each.key,
                    bindings,
                    &key_place,
                )?
                .unwrap_or(Value::Null);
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

    /// The variables for an expression at `place` that reads what `reads`
    /// names, each manifest found by `source`, and `deps`. What fills a slot
    /// may be secret, so `deps` and `env` count as secret values.
    fn bindings<'a>(
        &self,
        place: &str,
        instance: &Value,
        deps: &Value,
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
        // The instance as the API server has it, without the values of its
        // secret parameters, which only `params` holds.
        let stripped;
        let instance = if self.secret_parameters.list().is_empty() {
            instance
        } else {
            stripped = self.secret_parameters.strip(instance);
            &stripped
        };
        let resource = Cel::from_json(&self.resource, instance)
            .map_err(|e| failed(format!("the instance does not match its kind: {e}")))?;
        let (deps, refs) = refs::split(deps);
        let given = Cel::from_json(&self.deps, &deps)
            .map_err(|_| failed("what fills the slots does not match them".to_owned()))?;
        let referenced = Cel::from_json(&refs::refs_type(), &refs).map_err(|_| {
            failed("what the references name does not match their contracts".to_owned())
        })?;
        let mut bindings = Bindings::new()
            .with("params", params)
            .with("resource", resource)
            .with(DEPS, given)
            .with(REFS, referenced);
        bindings.mark_secret(DEPS);
        bindings.mark_secret(REFS);
        mapping::bind(&mut bindings, &deps);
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
        program
            .eval_with_random(bindings, &self.random)
            .map_err(|e| {
                if let EvalError::Lookup { function, key } = &e
                    && function == SECRET_FUNCTION
                {
                    return Problem::Secret {
                        place: place.to_owned(),
                        name: key.clone(),
                    };
                }
                if let EvalError::Function { function, message } = &e
                    && function == EXPAND_FUNCTION
                {
                    // Its messages show no value.
                    return match mapping::take_waiting() {
                        Some(dep) => Problem::Waiting {
                            place: place.to_owned(),
                            reference: format!("the outputs of the resource {dep:?}"),
                        },
                        None => Problem::Failed {
                            place: place.to_owned(),
                            message: format!("${{{expr}}}: {message}"),
                        },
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
    ) -> Result<Option<Value>, Problem> {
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
                self.fill_text(&manifest.programs, &manifest.waits, text, bindings, &place)
            }
            Value::Array(items) => {
                let mut out = Vec::new();
                for (i, item) in items.iter().enumerate() {
                    out.extend(self.fill(manifest, item, bindings, &format!("{path}[{i}]"))?);
                }
                Ok(Some(Value::Array(out)))
            }
            Value::Object(map) => {
                let mut out = Map::new();
                for (key, item) in map {
                    let child = if path.is_empty() {
                        key.clone()
                    } else {
                        format!("{path}.{key}")
                    };
                    if let Some(filled) = self.fill(manifest, item, bindings, &child)? {
                        out.insert(key.clone(), filled);
                    }
                }
                Ok(Some(Value::Object(out)))
            }
            other => Ok(Some(other.clone())),
        }
    }

    fn fill_text(
        &self,
        programs: &BTreeMap<String, Program>,
        reads: &BTreeSet<String>,
        text: &str,
        bindings: &Bindings,
        place: &str,
    ) -> Result<Option<Value>, Problem> {
        let failed = |message: String| Problem::Failed {
            place: place.to_owned(),
            message,
        };
        let exprs = expressions(text).map_err(&failed)?;
        let whole = matches!(exprs.as_slice(), [expr] if text.len() == expr.len() + 3);
        let mut values = Vec::new();
        for expr in &exprs {
            let program = programs
                .get(*expr)
                .ok_or_else(|| failed(format!("${{{expr}}} was not compiled")))?;
            let value = self.eval(place, expr, program, bindings, reads)?;
            if whole && matches!(value, Cel::Optional(None)) {
                // `optional.none()` as a whole value: the field is left out.
                return Ok(None);
            }
            let json = value.to_json().map_err(|e| {
                failed(if self.reads_secret(expr, bindings) {
                    format!("${{{expr}}} gave a value with no JSON form; {HIDDEN}")
                } else {
                    format!("${{{expr}}} gave a value with no JSON form: {e}")
                })
            })?;
            values.push(json);
        }
        if let (true, [value]) = (whole, values.as_slice()) {
            return Ok(Some(value.clone()));
        }
        let mut out = String::new();
        let mut rest = 0;
        for (expr, value) in exprs.iter().zip(values) {
            let body = expr.as_ptr() as usize - text.as_ptr() as usize;
            out.push_str(&text[rest..body - 2]);
            out.push_str(&as_text(value).map_err(|v| {
                failed(format!(
                    "${{{expr}}} gives {}, which cannot be written into text; give the whole value its own field",
                    shape(&v)
                ))
            })?);
            rest = body + expr.len() + 1;
        }
        out.push_str(&text[rest..]);
        Ok(Some(Value::String(out)))
    }
}

/// What an expression that reads the manifests `reads` waits for: those,
/// and what fills the slots and the references.
fn waits(reads: &BTreeSet<String>) -> BTreeSet<String> {
    let mut waits = reads.clone();
    waits.insert(DEPS.to_owned());
    waits.insert(REFS.to_owned());
    waits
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

/// Moves the keys of a Secret's `stringData` into its `data`, encoded, as
/// the API server stores them, so the live Secret has the field that is
/// kept; `stringData` goes when nothing is left in it.
fn into_data(object: &mut Value, keys: &[String]) {
    if keys.is_empty() {
        return;
    }
    for key in keys {
        let from = FieldPath::of(&["stringData", key]);
        if !from.get(object).is_some_and(Value::is_string) {
            continue;
        }
        let Some(Value::String(text)) = from.remove(object) else {
            continue;
        };
        FieldPath::of(&["data", key]).set(object, Value::String(STANDARD.encode(text)));
    }
    let emptied = object
        .get("stringData")
        .and_then(Value::as_object)
        .is_some_and(Map::is_empty);
    if emptied && let Some(map) = object.as_object_mut() {
        map.remove("stringData");
    }
}

/// Whether `object` is a Secret.
fn is_secret_object(object: &Value) -> bool {
    object["apiVersion"] == "v1" && object["kind"] == "Secret"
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

/// A value as text: a string as it is, null as nothing, a number or a bool
/// as JSON writes it; any other value back, for the caller's message.
fn as_text(value: Value) -> Result<String, Value> {
    match value {
        Value::String(s) => Ok(s),
        Value::Null => Ok(String::new()),
        v @ (Value::Number(_) | Value::Bool(_)) => Ok(v.to_string()),
        v => Err(v),
    }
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

/// Why `key`, given by `outputsFrom`, cannot be an output, if it cannot:
/// `listed` holds the outputs the template lists.
fn unlisted_key_fault(key: &str, listed: &BTreeMap<String, String>) -> Option<&'static str> {
    let valid = !key.is_empty()
        && key.len() <= 253
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if !valid {
        Some("which cannot be a Secret's key: letters, digits, -, _ and . only")
    } else if key == "type" || key == "provider" {
        Some("which the binding Secret's layout holds")
    } else if listed.contains_key(key) {
        Some("which the template's outputs also list")
    } else {
        None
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

    fn with_random() -> ResourceTemplateSpec {
        template(
            json!([
                {"id": "password", "template": {
                    "apiVersion": "v1", "kind": "Secret",
                    "metadata": {"name": "${resource.metadata.name}-password"},
                    "stringData": {"password": "${randomString(32)}", "user": "${params.size}"},
                }},
                {"id": "config", "template": {
                    "apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "${resource.metadata.name}"},
                    "data": {"token": "t-${randomString(4)}", "size": "${params.size}"},
                }, "yields": ["data.size"]},
            ]),
            None,
        )
    }

    #[test]
    fn a_random_field_is_yielded_so_it_is_drawn_once_and_kept() {
        let renderer = Renderer::new(&with_random()).expect("a renderer");
        let config = renderer
            .render_manifest("config", &instance(), &BTreeMap::new())
            .expect("rendered")
            .remove(0);
        assert_eq!(
            config.yields,
            [
                FieldPath::of(&["data", "size"]),
                FieldPath::of(&["data", "token"])
            ]
        );
        let token = config.object["data"]["token"].as_str().expect("a token");
        assert!(token.starts_with("t-") && token.len() == 6, "{token}");

        // A live Secret keeps its keys in data, so a random key of
        // stringData is rendered there, and that is the field yielded.
        let password = renderer
            .render_manifest("password", &instance(), &BTreeMap::new())
            .expect("rendered")
            .remove(0);
        assert_eq!(password.yields, [FieldPath::of(&["data", "password"])]);
        assert!(
            password.object.get("stringData").is_none(),
            "{}",
            password.object
        );
        assert_eq!(password.object["data"]["user"], STANDARD.encode("large"));
        let encoded = password.object["data"]["password"]
            .as_str()
            .expect("encoded");
        let decoded = String::from_utf8(STANDARD.decode(encoded).expect("base64")).expect("text");
        assert_eq!(decoded.len(), 32);
        assert!(
            decoded.bytes().all(|b| b.is_ascii_alphanumeric()),
            "{decoded}"
        );
    }

    #[test]
    fn a_placeholder_renders_the_same_every_time_and_stringdata_can_go() {
        let mut spec = with_random();
        spec.manifests[0].template["stringData"] = json!({"password": "${randomString(3)}"});
        let renderer = Renderer::new(&spec)
            .expect("a renderer")
            .with_placeholder_random();
        let render = || {
            renderer
                .render(&instance(), &Value::Null, &BTreeMap::new())
                .objects
        };
        let objects = render();
        assert_eq!(objects, render());
        assert_eq!(objects[0].object["data"], json!({"password": "eHh4"}));
        assert!(objects[0].object.get("stringData").is_none());
        assert_eq!(objects[1].object["data"]["token"], "t-xxxx");
    }

    #[test]
    fn a_manifest_reads_the_instance_s_namespace() {
        let spec = template(
            json!([{"id": "config", "template": {
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "${resource.metadata.__namespace__ + '-' + resource.metadata.name}"},
            }}]),
            None,
        );
        let plan = Renderer::new(&spec).expect("a renderer").render(
            &instance(),
            &json!({}),
            &BTreeMap::new(),
        );
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        assert_eq!(plan.objects[0].object["metadata"]["name"], "prod-shop");
    }

    #[test]
    fn the_secure_source_draws_letters_and_digits_anew_each_time() {
        let first = secure_random(32);
        assert_eq!(first.len(), 32);
        assert!(first.bytes().all(|b| ALPHABET.contains(&b)), "{first}");
        assert_ne!(first, secure_random(32));
        assert_eq!(secure_random(256).len(), 256);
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
        let plan = renderer.render(&instance(), &Value::Null, &BTreeMap::new());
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
            renderer.ready(
                &instance(),
                &Value::Null,
                &app(json!({"availableReplicas": 2}))
            ),
            Ok(true)
        );
        assert_eq!(
            renderer.ready(
                &instance(),
                &Value::Null,
                &app(json!({"availableReplicas": 1}))
            ),
            Ok(false)
        );
        assert_eq!(
            renderer.ready(&instance(), &Value::Null, &app(json!({}))),
            Err(Problem::Waiting {
                place: "readyWhen".into(),
                reference: "app.status.availableReplicas == params.replicas".into(),
            })
        );
        let plain = Renderer::new(&template(json!([]), None)).expect("a renderer");
        assert_eq!(
            plain.ready(&instance(), &Value::Null, &BTreeMap::new()),
            Ok(true)
        );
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
            renderer.keys("topics", &queue(&["orders", "payments"]), &Value::Null),
            Ok(Some(vec!["orders".to_owned(), "payments".to_owned()]))
        );
        assert_eq!(
            renderer.keys("index", &queue(&["orders"]), &Value::Null),
            Ok(None)
        );
    }

    #[test]
    fn the_order_of_the_items_changes_nothing() {
        let renderer = Renderer::new(&topics()).expect("a renderer");
        let first = renderer.render(
            &queue(&["orders", "payments", "audit"]),
            &Value::Null,
            &BTreeMap::new(),
        );
        let mut reordered = queue(&["audit", "orders", "payments"]);
        // The same items, each with its own partitions, in another order.
        reordered["spec"]["topics"] = json!([
            {"name": "audit", "partitions": 3},
            {"name": "orders", "partitions": 1},
            {"name": "payments", "partitions": 2},
        ]);
        assert_eq!(
            renderer.render(&reordered, &Value::Null, &BTreeMap::new()),
            first
        );
        let fewer = renderer.render(&queue(&["orders", "audit"]), &Value::Null, &BTreeMap::new());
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
        let plan = renderer.render(&instance, &Value::Null, &BTreeMap::new());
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
            renderer.ready(&instance, &Value::Null, &observed(&[("topics", live)])),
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
        assert_eq!(
            renderer.keys("topics", &none, &Value::Null),
            Ok(Some(Vec::new()))
        );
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
            renderer.outputs(&shop, &Value::Null, &BTreeMap::new(), &Secrets::new()),
            Err(Problem::Waiting {
                place: "output \"port\"".into(),
                reference: "server".into()
            })
        );
        assert_eq!(
            renderer.outputs(&shop, &Value::Null, &live, &Secrets::new()),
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
        let outputs = renderer
            .outputs(&shop, &Value::Null, &live, &secrets)
            .expect("outputs");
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

    /// The provider, with the keys of a store's Secret as outputs too.
    fn listing() -> ResourceTemplateSpec {
        let mut spec = provider();
        spec.outputs_from = Some("${secret(server.metadata.name + '-store')}".to_owned());
        spec
    }

    fn store(keys: &[(&str, &str)]) -> Secrets {
        let app = [("username", "app"), ("password", "app-pw")];
        [("shop-app", &app[..]), ("shop-store", keys)]
            .into_iter()
            .map(|(name, keys)| {
                let keys = keys
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect();
                (name.to_owned(), keys)
            })
            .collect()
    }

    #[test]
    fn outputs_from_adds_each_key_of_its_map_as_an_unlisted_output() {
        let renderer = Renderer::new(&listing()).expect("a renderer");
        assert!(renderer.has_outputs());
        let shop = json!({"metadata": {"name": "shop", "namespace": "prod"}, "spec": {}});
        let live = observed(&[(
            "server",
            json!({"metadata": {"name": "shop"}, "data": {"port": "5432"}}),
        )]);
        let secrets = store(&[("api-key", "k1"), ("TOKEN", "t0"), ("ca.crt", "pem")]);
        let outputs = renderer
            .outputs(&shop, &Value::Null, &live, &secrets)
            .expect("outputs");
        assert_eq!(
            outputs.keys().map(String::as_str).collect::<Vec<_>>(),
            ["TOKEN", "api-key", "ca.crt", "host", "port", "tls", "uri"]
        );
        assert_eq!(outputs["api-key"], "k1");
        assert_eq!(outputs["host"], "shop.example");
        assert!(renderer.is_unlisted_output("api-key"));
        assert!(!renderer.is_unlisted_output("host"));
        let plain = Renderer::new(&provider()).expect("a renderer");
        assert!(!plain.is_unlisted_output("api-key"));
        // Until the store's Secret is there, the outputs wait for it.
        assert_eq!(
            renderer.outputs(
                &shop,
                &Value::Null,
                &live,
                &store(&[]).into_iter().take(1).collect()
            ),
            Err(Problem::Secret {
                place: OUTPUTS_FROM.into(),
                name: "shop-store".into()
            })
        );
    }

    #[test]
    fn a_key_outputs_from_cannot_give_stops_the_outputs_naming_it() {
        let renderer = Renderer::new(&listing()).expect("a renderer");
        let shop = json!({"metadata": {"name": "shop", "namespace": "prod"}, "spec": {}});
        let live = observed(&[(
            "server",
            json!({"metadata": {"name": "shop"}, "data": {"port": "5432"}}),
        )]);
        for key in ["host", "type", "provider", "a b", "ключ"] {
            let secrets = store(&[("fine", "v1"), (key, "hidden-value")]);
            let problem = renderer
                .outputs(&shop, &Value::Null, &live, &secrets)
                .expect_err(key);
            let Problem::Failed { place, message } = &problem else {
                panic!("{key}: {problem:?}");
            };
            assert_eq!(place, OUTPUTS_FROM);
            assert!(message.contains(&format!("{key:?}")), "{key}: {message}");
            assert!(!problem.to_string().contains("hidden-value"), "{problem}");
        }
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
            .outputs(&shop, &Value::Null, &live, &secrets)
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
            .outputs(&shop, &Value::Null, &live, &secrets)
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
            .keys("topics", &lacking, &Value::Null)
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
        assert_eq!(
            renderer.keys("topics", &none, &Value::Null),
            Ok(Some(Vec::new()))
        );
    }

    /// A template with an optional slot `backup` whose `store` renders only
    /// while the slot is filled, or `params.size` is `large`.
    fn optional_store() -> ResourceTemplateSpec {
        let mut spec = template(
            json!([
                {"id": "db", "template": {
                    "apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "${resource.metadata.name}"},
                }},
                {"id": "store", "includeWhen": "${has(deps.backup) || params.size == 'large'}",
                 "template": {
                    "apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "${resource.metadata.name}-store"},
                    "data": {"db": "${db.metadata.name}"},
                }},
            ]),
            None,
        );
        spec.requires.insert(
            "backup".to_owned(),
            serde_json::from_value(json!({"contract": "toy/v1", "optional": true}))
                .expect("a slot"),
        );
        spec
    }

    #[test]
    fn a_manifest_renders_only_while_its_include_when_holds() {
        let renderer = Renderer::new(&optional_store()).expect("compiles");
        let orders = |size: &str| json!({"metadata": {"name": "orders"}, "spec": {"size": size}});
        let filled = json!({"backup": {"bindingSecret": "b", "outputs": {}}});
        let names = |plan: Plan| -> Vec<String> {
            assert!(plan.problems.is_empty(), "{:?}", plan.problems);
            plan.objects
                .iter()
                .map(|o| {
                    o.object["metadata"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect()
        };
        assert_eq!(
            names(renderer.render(&orders("small"), &Value::Null, &BTreeMap::new())),
            ["orders"]
        );
        assert_eq!(
            names(renderer.render(&orders("small"), &filled, &BTreeMap::new())),
            ["orders", "orders-store"]
        );
        assert_eq!(
            names(renderer.render(&orders("large"), &Value::Null, &BTreeMap::new())),
            ["orders", "orders-store"]
        );
        assert_eq!(
            renderer.included("store", &orders("small"), &Value::Null),
            Ok(false)
        );
        assert_eq!(
            renderer.included("store", &orders("small"), &filled),
            Ok(true)
        );
        assert_eq!(
            renderer.included("db", &orders("small"), &Value::Null),
            Ok(true)
        );
    }

    #[test]
    fn include_when_is_one_bool_over_the_spec_and_slots_and_nothing_reads_its_manifest() {
        let refused = |change: &dyn Fn(&mut ResourceTemplateSpec)| {
            let mut spec = optional_store();
            change(&mut spec);
            let r = crate::check(&spec).expect_err("refused");
            assert_eq!(r.reason, reason::INVALID_INCLUDE_WHEN, "{r}");
            r.message
        };
        let set = |text: &'static str| {
            move |spec: &mut ResourceTemplateSpec| {
                spec.manifests[1].include_when = Some(text.to_owned());
            }
        };
        assert!(refused(&set("${params.size}")).contains("not bool"));
        assert!(refused(&set("${db.metadata.name != ''}")).contains("reads \"db\""));
        assert!(refused(&set("on ${has(deps.backup)}")).contains("one expression"));
        assert!(refused(&set("${randomString(1) == 'a'}")).contains("calls randomString()"));
        let read = refused(&|spec: &mut ResourceTemplateSpec| {
            spec.manifests[0].template["data"] = json!({"store": "${store.metadata.name}"});
            spec.manifests.swap(0, 1);
        });
        assert!(read.contains("reads \"store\""), "{read}");
        let ready = refused(&|spec: &mut ResourceTemplateSpec| {
            spec.ready_when = Some("${has(store.data)}".to_owned());
        });
        assert!(ready.starts_with("readyWhen reads \"store\""), "{ready}");
    }

    #[test]
    fn a_field_whose_expression_gives_no_value_is_left_out() {
        let spec = template(
            json!([{"id": "config", "template": {
                "apiVersion": "v1", "kind": "ConfigMap",
                "metadata": {"name": "c"},
                "data": {
                    "size": "${params.size != '' ? optional.of(params.size) : optional.none()}",
                    "note": "size: ${params.size}",
                },
                "list": ["a", "${params.size != '' ? optional.of('b') : optional.none()}"],
            }}]),
            None,
        );
        let renderer = Renderer::new(&spec).expect("compiles");
        let render = |size: &str| {
            let instance = json!({"metadata": {"name": "c"}, "spec": {"size": size}});
            renderer
                .render_manifest("config", &instance, &BTreeMap::new())
                .expect("renders")[0]
                .object
                .clone()
        };
        let set = render("large");
        assert_eq!(set["data"], json!({"size": "large", "note": "size: large"}));
        assert_eq!(set["list"], json!(["a", "b"]));
        let unset = render("");
        assert_eq!(unset["data"], json!({"note": "size: "}));
        assert_eq!(unset["list"], json!(["a"]));
    }

    /// A template with a route for large instances, an output of no
    /// contract and a condition of its own.
    fn exposed() -> ResourceTemplateSpec {
        let mut spec = template(
            json!([
                {"id": "route", "forEach": "${params.size == 'large' ? ['route'] : []}",
                 "key": "${each}", "template": {
                    "apiVersion": "v1", "kind": "ConfigMap",
                    "metadata": {"name": "${resource.metadata.name}-route"},
                    "data": {"host": "${resource.metadata.name}.apps.example.com"},
                }},
            ]),
            None,
        );
        spec.outputs = BTreeMap::from([(
            "url".to_owned(),
            "${'route' in route ? 'https://' + route['route'].data.host : ''}".to_owned(),
        )]);
        spec.conditions = BTreeMap::from([(
            "Unrouted".to_owned(),
            "${'route' in route ? '' : 'no route: ' + params.size}".to_owned(),
        )]);
        spec
    }

    #[test]
    fn an_output_needs_no_contract() {
        let renderer = Renderer::new(&exposed()).expect("a renderer");
        assert!(renderer.provides().is_empty());
        assert!(renderer.has_outputs());
        let route = renderer
            .render_manifest("route", &instance(), &BTreeMap::new())
            .expect("rendered")
            .remove(0);
        assert_eq!(
            route.object["data"],
            json!({"host": "shop.apps.example.com"})
        );
        let routed = observed(&[(
            "route",
            json!({"route": {"data": {"host": "shop.apps.example.com"}}}),
        )]);
        assert_eq!(
            renderer.outputs(&instance(), &Value::Null, &routed, &Secrets::new()),
            Ok(BTreeMap::from([(
                "url".to_owned(),
                "https://shop.apps.example.com".to_owned()
            )]))
        );
    }

    #[test]
    fn a_template_condition_gives_its_message_while_it_holds_and_waits_for_what_it_reads() {
        let renderer = Renderer::new(&exposed()).expect("a renderer");
        assert_eq!(renderer.condition_types().collect::<Vec<_>>(), ["Unrouted"]);
        let waiting = renderer.conditions(&instance(), &Value::Null, &BTreeMap::new());
        assert!(
            matches!(&waiting["Unrouted"], Err(Problem::Waiting { reference, .. }) if reference == "route"),
            "{waiting:?}"
        );
        let none = observed(&[("route", json!({}))]);
        assert_eq!(
            renderer.conditions(&instance(), &Value::Null, &none)["Unrouted"],
            Ok("no route: large".to_owned())
        );
        let routed = observed(&[(
            "route",
            json!({"route": {"metadata": {"name": "shop-route"}}}),
        )]);
        assert_eq!(
            renderer.conditions(&instance(), &Value::Null, &routed)["Unrouted"],
            Ok(String::new())
        );
    }

    #[test]
    fn a_secret_parameter_renders_from_its_value_into_a_secret_and_never_into_resource() {
        let spec: ResourceTemplateSpec = serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "Repo", "plural": "repos", "version": "v1"},
            "templateVersion": "1.0.0",
            "parameters": {"type": "object", "required": ["token"], "properties": {
                "url": {"type": "string"},
                "token": {"type": "string", "x-appbahn-secret": true},
            }},
            "manifests": [{"id": "creds", "template": {
                "apiVersion": "v1", "kind": "Secret",
                "metadata": {"name": "${resource.metadata.name}-creds",
                    "annotations": {"hash": "${digest(params.token)}"}},
                "stringData": {"token": "${params.token}", "broken": "${params.token + string(1 / (size(params.token) - 3))}"},
            }}],
        }))
        .expect("a template");
        let renderer = Renderer::new(&spec).expect("a renderer");
        let secret = renderer.secret_parameters();
        assert_eq!(secret.list()[0].key(), "token");
        let instance = json!({"metadata": {"name": "app"}, "spec": {"url": "https://x"}});
        assert_eq!(
            secret.fill(&instance, &BTreeMap::new()),
            Err(crate::parameters::Refused::Missing("token".to_owned()))
        );
        let values = BTreeMap::from([("token".to_owned(), "s3cret".to_owned())]);
        let filled = secret.fill(&instance, &values).expect("filled");
        let objects = renderer
            .render_manifest("creds", &filled, &BTreeMap::new())
            .expect("rendered");
        let object = &objects[0].object;
        assert_eq!(object["data"]["token"], json!(STANDARD.encode("s3cret")));
        assert_ne!(object["metadata"]["annotations"]["hash"], "s3cret");
        // A failing expression that reads it shows nothing of it.
        let three = BTreeMap::from([("token".to_owned(), "abc".to_owned())]);
        let failed = renderer
            .render_manifest(
                "creds",
                &secret.fill(&instance, &three).expect("filled"),
                &BTreeMap::new(),
            )
            .expect_err("a division by zero");
        assert!(failed.to_string().contains(HIDDEN), "{failed}");
        assert!(!failed.to_string().contains("abc"), "{failed}");
        // `resource` has no field for it: the value is in `params` alone.
        let mut reading = spec.clone();
        reading.manifests[0].template["metadata"]["annotations"]["token"] =
            json!("${resource.spec.token}");
        let r = Renderer::new(&reading).expect_err("no such field");
        assert!(r.message.contains("undefined field 'token'"), "{r}");
    }

    #[test]
    fn secret_reads_only_a_secret_the_instance_rendered_or_one_its_objects_own() {
        let mut applied = Applied::default();
        applied.note(&json!({"apiVersion": "v1", "kind": "ConfigMap",
                             "metadata": {"name": "server", "uid": "u-1"}}));
        applied.note(&json!({"apiVersion": "v1", "kind": "Secret",
                             "metadata": {"name": "env", "uid": "u-2"}}));
        assert_eq!(applied.refusal("env", std::iter::empty()), None);
        assert_eq!(
            applied.refusal("server-app", ["u-0", "u-1"].into_iter()),
            None
        );
        assert_eq!(
            applied.refusal("other", ["u-9"].into_iter()).as_deref(),
            Some("the Secret other, which no object the instance renders owns")
        );
    }
}
