//! The expressions of a template: where its manifests hold them, what each
//! reads, the order that gives its manifests, and how one compiles.

use std::collections::BTreeSet;

use appbahn_api::ResourceTemplateSpec;
use appbahn_cel::{Env, Program, Type};

use crate::path::{Step, at, show, strings};
use crate::rejection::{Rejection, reason};

/// Compiles one expression into its program.
pub(crate) fn program(env: &Env, place: &str, expr: &str) -> Result<Program, Rejection> {
    match env.compile(expr) {
        Ok(program) => Ok(program),
        Err(error) => {
            let unknown = error.issues().iter().find_map(|issue| {
                let name = issue.message().strip_prefix("undeclared reference to '")?;
                Some(name.split('\'').next().unwrap_or(name).to_owned())
            });
            Err(match unknown {
                Some(name) if name == "each" && !is_call(expr, &name) => Rejection::new(
                    reason::INVALID_FOR_EACH,
                    format!(
                        "{place}: ${{{expr}}} reads each, which only a manifest with forEach has"
                    ),
                ),
                Some(name) if is_call(expr, &name) => Rejection::new(
                    reason::UNKNOWN_FUNCTION,
                    format!(
                        "{place}: ${{{expr}}} calls {name}(), which is not a function of the template language"
                    ),
                ),
                Some(name) => Rejection::new(
                    reason::UNKNOWN_MANIFEST,
                    format!(
                        "{place}: ${{{expr}}} reads {name:?}, which is neither params, resource nor a manifest id"
                    ),
                ),
                None => {
                    let faults: Vec<_> = error.issues().iter().map(|i| i.message()).collect();
                    Rejection::new(
                        reason::INVALID_EXPRESSION,
                        format!("{place}: ${{{expr}}}: {}", faults.join("; ")),
                    )
                }
            })
        }
    }
}

/// Compiles one expression, and returns its type.
pub(crate) fn compile(env: &Env, place: &str, expr: &str) -> Result<Type, Rejection> {
    program(env, place, expr).map(|p| p.result_type().clone())
}

/// Whether `name` is called in the expression: `name(` or `.name(`.
pub(crate) fn is_call(expr: &str, name: &str) -> bool {
    expr.match_indices(name).any(|(at, _)| {
        let before = expr[..at].chars().next_back();
        let after = expr[at + name.len()..].trim_start();
        !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') && after.starts_with('(')
    })
}

/// The variables an expression reads, so `db.status.ready` reads `db` and
/// `params.db` does not. A macro's own variable is not one: in
/// `params.names.map(db, db)` the `db` is each name. An expression that does
/// not parse reads every identifier outside quoted strings that does not
/// follow a dot.
pub fn roots(expr: &str) -> BTreeSet<String> {
    appbahn_cel::free_variables(expr)
        .unwrap_or_else(|| lexical_roots(expr).into_iter().map(str::to_owned).collect())
}

fn lexical_roots(expr: &str) -> BTreeSet<&str> {
    let bytes = expr.as_bytes();
    let mut out = BTreeSet::new();
    let mut after_dot = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\'' | b'"' => {
                i = appbahn_cel::skip_quoted(bytes, i);
                after_dot = false;
            }
            b'.' => {
                after_dot = true;
                i += 1;
            }
            b'0'..=b'9' => {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.') {
                    i += 1;
                }
                after_dot = false;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let word = &expr[start..i];
                let prefix = matches!(bytes.get(i), Some(b'\'' | b'"'))
                    && [
                        "r", "R", "b", "B", "rb", "br", "RB", "BR", "Rb", "rB", "bR", "Br",
                    ]
                    .contains(&word);
                if !after_dot && !prefix {
                    out.insert(word);
                }
                after_dot = false;
            }
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            _ => {
                after_dot = false;
                i += 1;
            }
        }
    }
    out
}

/// An expression of a manifest, and where it is.
pub(crate) struct Found {
    /// Where, for messages: `manifest "db" at spec.storage.size`.
    pub place: String,
    /// The expression, without its `${…}`.
    pub expr: String,
    /// The path to its string, from the manifest.
    pub at: Vec<Step>,
}

/// Every expression of a manifest, with the place it is at. A rejection's
/// path is from the manifest.
pub(crate) fn manifest_expressions(
    manifest: &appbahn_api::Manifest,
) -> Result<Vec<Found>, Rejection> {
    let mut out = Vec::new();
    for (path, text) in strings(&manifest.template) {
        let place = if path.is_empty() {
            format!("manifest {:?}", manifest.id)
        } else {
            format!("manifest {:?} at {}", manifest.id, show(&path))
        };
        let mut at = at!["template"];
        at.extend(path);
        for expr in expressions(&text).map_err(|m| {
            Rejection::new(reason::INVALID_EXPRESSION, format!("{place}: {m}")).at(at.clone())
        })? {
            out.push(Found {
                place: place.clone(),
                expr: expr.to_owned(),
                at: at.clone(),
            });
        }
    }
    Ok(out)
}

/// The manifest ids each manifest reads, by index.
pub(crate) fn reads(spec: &ResourceTemplateSpec) -> Result<Vec<BTreeSet<String>>, Rejection> {
    let ids: BTreeSet<&str> = spec.manifests.iter().map(|m| m.id.as_str()).collect();
    spec.manifests
        .iter()
        .enumerate()
        .map(|(i, m)| {
            Ok(manifest_expressions(m)
                .map_err(|r| r.within(&[Step::from("manifests"), Step::Index(i)]))?
                .iter()
                .flat_map(|f| roots(&f.expr))
                .filter(|r| ids.contains(r.as_str()))
                .collect())
        })
        .collect()
}

/// The order to apply the manifests in, as indexes: each after the ones it
/// reads, and otherwise in the order the template lists them.
pub fn order(spec: &ResourceTemplateSpec) -> Result<Vec<usize>, Rejection> {
    let reads = reads(spec)?;
    let mut done: Vec<bool> = vec![false; spec.manifests.len()];
    let mut out = Vec::new();
    while out.len() < spec.manifests.len() {
        let next = (0..spec.manifests.len()).find(|&i| {
            !done[i]
                && reads[i].iter().all(|id| {
                    spec.manifests
                        .iter()
                        .position(|m| &m.id == id)
                        .is_some_and(|j| j != i && done[j])
                })
        });
        let Some(i) = next else {
            let left: Vec<usize> = (0..spec.manifests.len()).filter(|&i| !done[i]).collect();
            let names: Vec<String> = left
                .iter()
                .map(|&i| format!("{:?}", spec.manifests[i].id))
                .collect();
            return Err(Rejection::new(
                reason::REFERENCE_CYCLE,
                format!(
                    "the manifests {} read each other in a cycle, so none can be applied first",
                    names.join(", ")
                ),
            )
            .at(at!["manifests", left.first().copied().unwrap_or_default()]));
        };
        done[i] = true;
        out.push(i);
    }
    Ok(out)
}

/// The one expression `text` is, written `${…}` with no text around it;
/// the message says what `place` is instead.
pub(crate) fn one_expression<'t>(text: &'t str, place: &str) -> Result<&'t str, String> {
    let exprs = expressions(text).map_err(|m| format!("{place}: {m}"))?;
    let [expr] = exprs.as_slice() else {
        return Err(format!("{place} must be one expression, written ${{…}}"));
    };
    if text.trim().len() != expr.len() + 3 {
        return Err(format!(
            "{place} must be one expression, written ${{…}}, with no text around it"
        ));
    }
    Ok(expr)
}

/// The expressions in a string, each the text between `${` and its closing
/// `}`. Braces inside the expression, in map literals and in quoted strings,
/// do not close it.
pub fn expressions(text: &str) -> Result<Vec<&str>, String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(start) = text[i..].find("${").map(|p| p + i) {
        let body = start + 2;
        let mut depth = 0usize;
        let mut quote: Option<u8> = None;
        let mut j = body;
        let end = loop {
            let Some(&b) = bytes.get(j) else {
                return Err(format!(
                    "the expression at offset {start} has no closing }}"
                ));
            };
            match quote {
                Some(_) if b == b'\\' => j += 1,
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None => match b {
                    b'\'' | b'"' => quote = Some(b),
                    b'{' => depth += 1,
                    b'}' if depth == 0 => break j,
                    b'}' => depth -= 1,
                    _ => {}
                },
            }
            j += 1;
        };
        let expr = &text[body..end];
        if expr.trim().is_empty() {
            return Err(format!("the expression at offset {start} is empty"));
        }
        out.push(expr);
        i = end + 1;
    }
    Ok(out)
}
