//! The corpus: environments built from operator schemas, and the expressions
//! a template would write, each with its expected type and value or its
//! expected compile error. The files are in `tests/data/`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use appbahn_cel::{Bindings, Env, Type, Value, crd_schema};
use serde::Deserialize;
use serde_json::Value as Json;

/// The case files, relative to `tests/data/`.
const FILES: [&str; 8] = [
    "corpus/params.toml",
    "corpus/status.toml",
    "corpus/strings.toml",
    "corpus/lists.toml",
    "corpus/optionals.toml",
    "corpus/kubernetes.toml",
    "corpus/cache.toml",
    "corpus/ill-typed.toml",
];

/// The directory of the test data: in the engine crate, whose tests include
/// this file, or above, for the WebAssembly guest's tests, which include it
/// too.
pub fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|dir| dir.join("tests/data"))
        .find(|dir| dir.join("corpus").is_dir())
        .expect("the engine crate's tests/data")
}

fn read(path: &str) -> Result<String, String> {
    let full = data().join(path);
    std::fs::read_to_string(&full).map_err(|e| format!("{}: {e}", full.display()))
}

fn yaml(path: &str) -> Result<Json, String> {
    serde_saphyr::from_str(&read(path)?).map_err(|e| format!("{path}: {e}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvFile {
    /// A YAML file with one top-level key per variable.
    bindings: String,
    vars: BTreeMap<String, VarFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VarFile {
    /// A CRD: the variable is an object of its kind.
    crd: Option<String>,
    /// An OpenAPI v3 schema, such as a template's parameters.
    schema: Option<String>,
}

/// A variable of an environment.
pub struct Var {
    pub ty: Type,
    /// Its OpenAPI schema: a CRD's root schema, or a parameters schema.
    pub schema: Json,
    /// Whether the schema is a resource's root, with `apiVersion`, `kind`
    /// and `metadata`.
    pub resource: bool,
    /// Its value in the corpus.
    pub json: Json,
}

/// An environment with the values its variables have in the corpus.
pub struct Environment {
    pub env: Env,
    pub vars: BTreeMap<String, Var>,
    pub bindings: Bindings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CaseFile {
    env: String,
    library: Option<String>,
    #[serde(rename = "case", default)]
    cases: Vec<RawCase>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCase {
    name: String,
    expr: String,
    env: Option<String>,
    library: Option<String>,
    #[serde(rename = "type")]
    ty: Option<String>,
    value: Option<String>,
    error: Option<String>,
}

/// One corpus expression.
pub struct Case {
    pub file: String,
    pub name: String,
    pub env: String,
    /// The Kubernetes library the case exercises, if any.
    pub library: Option<String>,
    pub expr: String,
    pub expect: Expect,
}

pub enum Expect {
    /// Compiles to this type and evaluates to the value this literal writes.
    Value { ty: String, literal: String },
    /// Fails to compile with an error that contains this text.
    Error(String),
}

pub struct Corpus {
    pub environments: BTreeMap<String, Environment>,
    pub cases: Vec<Case>,
}

impl Corpus {
    pub fn load() -> Corpus {
        load().unwrap_or_else(|e| panic!("the corpus loads: {e}"))
    }

    /// The cases that evaluate to a value, with their environments.
    pub fn values(&self) -> impl Iterator<Item = (&Case, &Environment)> {
        self.cases
            .iter()
            .filter(|c| matches!(c.expect, Expect::Value { .. }))
            .map(|c| (c, &self.environments[&c.env]))
    }
}

fn load() -> Result<Corpus, String> {
    let env_files: BTreeMap<String, EnvFile> =
        toml::from_str(&read("corpus/environments.toml")?)
            .map_err(|e| format!("corpus/environments.toml: {e}"))?;
    let mut environments = BTreeMap::new();
    for (name, file) in env_files {
        let values = yaml(&file.bindings)?;
        let mut vars = BTreeMap::new();
        for (var, v) in &file.vars {
            let type_name = format!("{name}.{var}");
            let (ty, schema, resource) = match (&v.crd, &v.schema) {
                (Some(crd), None) => {
                    let schema = crd_schema(&yaml(crd)?)?.clone();
                    (
                        Type::from_resource_schema(&type_name, &schema),
                        schema,
                        true,
                    )
                }
                (None, Some(path)) => {
                    let schema = yaml(path)?;
                    (Type::from_schema(&type_name, &schema), schema, false)
                }
                _ => return Err(format!("{name}.{var}: give a crd or a schema")),
            };
            let json = values
                .get(var)
                .cloned()
                .ok_or_else(|| format!("{}: no {var}", file.bindings))?;
            vars.insert(
                var.clone(),
                Var {
                    ty,
                    schema,
                    resource,
                    json,
                },
            );
        }
        let env = Env::new(vars.iter().map(|(n, v)| (n.clone(), v.ty.clone())))
            .map_err(|e| format!("{name}: {e}"))?;
        let bindings = vars
            .iter()
            .map(|(n, v)| Ok((n.clone(), Value::from_json(&v.ty, &v.json)?)))
            .collect::<Result<Bindings, appbahn_cel::ValueError>>()
            .map_err(|e| format!("{name}: {e}"))?;
        environments.insert(
            name,
            Environment {
                env,
                vars,
                bindings,
            },
        );
    }
    let mut cases = Vec::new();
    for path in FILES {
        let file: CaseFile = toml::from_str(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
        for c in file.cases {
            let expect = match (c.ty, c.value, c.error) {
                (Some(ty), Some(literal), None) => Expect::Value { ty, literal },
                (None, None, Some(e)) => Expect::Error(e),
                _ => return Err(format!("{path}: {}: give type and value, or error", c.name)),
            };
            let env = c.env.unwrap_or_else(|| file.env.clone());
            if !environments.contains_key(&env) {
                return Err(format!("{path}: {}: no environment {env}", c.name));
            }
            cases.push(Case {
                file: path.to_string(),
                name: c.name,
                env,
                library: c.library.or_else(|| file.library.clone()),
                expr: c.expr,
                expect,
            });
        }
    }
    Ok(Corpus {
        environments,
        cases,
    })
}
