//! Text with expressions in it, such as the value of an app's environment
//! variable: `postgres://${{ deps.db.host }}/shop`.
//!
//! Every `${{ … }}` is an expression that reads only the outputs of the
//! resources an instance uses, as `deps.<name>.<key>` or
//! `deps.<name>['ca.crt']`. Text outside `${{ }}` is kept as it is, so
//! `${HOME}` stays; `$${{` writes a literal `${{`.
//!
//! The renderer expands such text with these rules, and the web console
//! checks and completes it with the same ones as a person types.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::LazyLock;

use serde_json::Value as Json;

use crate::reads::{skip_quoted, walk};
use crate::{Bindings, CompileError, Env, Key, Program, Type, Value, free_variables};

/// Opens an expression.
pub const OPEN: &str = "${{";

/// Closes an expression.
pub const CLOSE: &str = "}}";

/// Writes a literal [`OPEN`].
pub const ESCAPED: &str = "$${{";

/// The variable expressions read: a map from each resource's name to its
/// outputs.
pub const ROOT: &str = "deps";

/// The output keys of each resource the instance uses, by its name; `None`
/// for one whose outputs are not known, or not there yet.
pub type Resources = BTreeMap<String, Option<BTreeSet<String>>>;

/// One piece of a text, with the bytes it takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// Text kept as it is.
    Plain(Range<usize>),
    /// An [`ESCAPED`].
    Escaped(Range<usize>),
    /// An expression.
    Expression {
        /// All of it, from its [`OPEN`].
        whole: Range<usize>,
        /// What it holds.
        body: Range<usize>,
        /// Whether it has its [`CLOSE`]; one without goes on to the end.
        closed: bool,
    },
}

/// The pieces of `text`, in order.
pub fn pieces(text: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        // An escape starts one byte before the opening it holds.
        let open = rest.find(OPEN).map(|o| at + o);
        let escaped = rest.find(ESCAPED).map(|e| at + e);
        let (start, piece, end) = match (open, escaped) {
            (Some(o), Some(e)) if e < o => {
                let end = e + ESCAPED.len();
                (e, Piece::Escaped(e..end), end)
            }
            (Some(o), _) => {
                let body = o + OPEN.len();
                let close = close(&text[body..]).map(|c| body + c);
                let end = close.map_or(text.len(), |c| c + CLOSE.len());
                let piece = Piece::Expression {
                    whole: o..end,
                    body: body..close.unwrap_or(text.len()),
                    closed: close.is_some(),
                };
                (o, piece, end)
            }
            (None, _) => {
                out.push(Piece::Plain(at..text.len()));
                break;
            }
        };
        if start > at {
            out.push(Piece::Plain(at..start));
        }
        out.push(piece);
        at = end;
    }
    out
}

/// Where the expression starting `body` ends: the `}}` outside quotes and
/// outside any braces it opens.
fn close(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' => {
                i = skip_quoted(bytes, i);
                continue;
            }
            b'{' => depth += 1,
            b'}' if depth > 0 => depth -= 1,
            b'}' if bytes.get(i + 1) == Some(&b'}') => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// What is wrong with an expression, and where, in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    /// What it is.
    pub kind: FaultKind,
    /// The part of the text it is in.
    pub span: Range<usize>,
}

/// What can be wrong with an expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FaultKind {
    /// It has no [`CLOSE`].
    Unclosed,
    /// It holds nothing.
    Empty,
    /// It reads this name, which is not [`ROOT`].
    Name(String),
    /// It reads this resource, which the instance does not use.
    Resource(String),
    /// It reads this resource, whose outputs are not known.
    Unknown(String),
    /// It reads an output the resource does not have.
    Output {
        /// The resource.
        resource: String,
        /// The output's key.
        key: String,
    },
    /// It does not compile, for this reason.
    Invalid(String),
    /// It gives a list or a map, not text.
    NotText,
    /// It compiles, and fails when it runs.
    Failed,
}

/// The environment expressions compile in; `None` never happens, as its one
/// variable is well named.
pub(crate) static ENV: LazyLock<Option<Env>> = LazyLock::new(|| {
    let keys = Type::Map(Box::new(Type::String), Box::new(Type::String));
    Env::new([(ROOT, Type::Map(Box::new(Type::String), Box::new(keys)))]).ok()
});

/// Compiles the expression `expr`, the inside of a `${{ }}`, over the
/// outputs of `resources`. Its faults, never none, are in order: what it
/// reads that it may not, then what does not compile, each in bytes of
/// `expr`.
pub fn compile(expr: &str, resources: &Resources) -> Result<Program, Vec<Fault>> {
    if expr.trim().is_empty() {
        return Err(vec![Fault {
            kind: FaultKind::Empty,
            span: 0..expr.len(),
        }]);
    }
    let mut faults = misread(expr, resources);
    // What does not compile only for the name it reads is said once.
    if faults.iter().any(|f| matches!(f.kind, FaultKind::Name(_))) {
        return Err(faults);
    }
    let compiled = match ENV.as_ref() {
        Some(env) => env.compile(expr).map_err(|e| invalid(expr, &e)),
        None => Err(Vec::new()),
    };
    match compiled {
        Err(more) => faults.extend(more),
        Ok(program) => {
            if matches!(program.result_type(), Type::List(_) | Type::Map(..)) {
                faults.push(Fault {
                    kind: FaultKind::NotText,
                    span: trimmed(expr),
                });
            }
            if faults.is_empty() {
                return Ok(program);
            }
        }
    }
    Err(faults)
}

/// What `expr` reads that it may not, or that is not known.
fn misread(expr: &str, resources: &Resources) -> Vec<Fault> {
    let reads = walk(expr, false);
    let mut faults: Vec<Fault> = free_variables(expr)
        .unwrap_or_default()
        .into_iter()
        .filter(|name| name != ROOT)
        .map(|name| Fault {
            span: reads
                .iter()
                .find(|r| r.root == name)
                .map_or_else(|| trimmed(expr), |r| r.span.clone()),
            kind: FaultKind::Name(name),
        })
        .collect();
    for read in reads.into_iter().filter(|r| r.root == ROOT) {
        let mut path = read.path.into_iter().flatten();
        let Some(resource) = path.next() else {
            continue;
        };
        let kind = match (resources.get(&resource), path.next()) {
            (None, _) => FaultKind::Resource(resource),
            (Some(None), _) => FaultKind::Unknown(resource),
            (Some(Some(keys)), Some(key)) if !keys.contains(&key) => {
                FaultKind::Output { resource, key }
            }
            _ => continue,
        };
        faults.push(Fault {
            kind,
            span: read.span,
        });
    }
    faults
}

fn invalid(expr: &str, error: &CompileError) -> Vec<Fault> {
    error
        .issues()
        .iter()
        .map(|issue| {
            let span = issue.span();
            let end = span.end.min(expr.len());
            Fault {
                kind: FaultKind::Invalid(issue.message().to_owned()),
                span: span.start.min(end)..end,
            }
        })
        .collect()
}

/// `expr` without the white space around it.
fn trimmed(expr: &str) -> Range<usize> {
    let start = expr.len() - expr.trim_start().len();
    start..start + expr.trim().len()
}

/// The outputs of each resource, by its name: each key with its value.
pub type Outputs = BTreeMap<String, BTreeMap<String, String>>;

/// The text the compiled expression `program` gives over `outputs`: text as
/// it is, a number or a bool as it is written, and nothing for null.
/// [`FaultKind::NotText`] for a value of another type, and
/// [`FaultKind::Failed`] when it has none.
pub fn text_of(program: &Program, outputs: &Outputs) -> Result<String, FaultKind> {
    let map = |entries: BTreeMap<Key, Value>| Value::Map(entries.into_iter().collect());
    let deps = map(outputs
        .iter()
        .map(|(resource, keys)| {
            let keys = keys
                .iter()
                .map(|(key, value)| (Key::String(key.clone()), Value::String(value.clone())))
                .collect();
            (Key::String(resource.clone()), map(keys))
        })
        .collect());
    let value = program
        .eval(&Bindings::new().with(ROOT, deps))
        .map_err(|_| FaultKind::Failed)?;
    match value.to_json() {
        Ok(Json::String(text)) => Ok(text),
        Ok(scalar @ (Json::Number(_) | Json::Bool(_))) => Ok(scalar.to_string()),
        Ok(Json::Null) => Ok(String::new()),
        _ => Err(FaultKind::NotText),
    }
}

/// What a person may see of the outputs of each resource, by its name: each
/// key with its value, `None` for one kept from them; `None` for a resource
/// whose outputs are not known.
pub type Visible = BTreeMap<String, Option<BTreeMap<String, Option<String>>>>;

/// A part of a text's value, as a person may see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Its text.
    Text(String),
    /// The value of an expression that reads one kept from them.
    Hidden,
    /// The value of an expression that has none: it reads what is not known,
    /// or something is wrong with it.
    Unknown,
}

/// The value of `text` as far as `visible` tells it. An expression that may
/// read a value kept from the person is hidden whole.
pub fn preview(text: &str, visible: &Visible) -> Vec<Shown> {
    let resources: Resources = visible
        .iter()
        .map(|(name, keys)| {
            let keys = keys.as_ref().map(|k| k.keys().cloned().collect());
            (name.clone(), keys)
        })
        .collect();
    let outputs: Outputs = visible
        .iter()
        .filter_map(|(name, keys)| {
            let known = keys.as_ref()?.iter();
            let known = known.filter_map(|(k, v)| Some((k.clone(), v.clone()?)));
            Some((name.clone(), known.collect()))
        })
        .collect();
    let mut out: Vec<Shown> = Vec::new();
    for piece in pieces(text) {
        let shown = match piece {
            Piece::Plain(span) => Shown::Text(text[span].to_owned()),
            Piece::Escaped(_) => Shown::Text(OPEN.to_owned()),
            Piece::Expression { closed: false, .. } => Shown::Unknown,
            Piece::Expression { body, .. } => {
                let expr = &text[body];
                match compile(expr, &resources) {
                    Err(_) => Shown::Unknown,
                    Ok(_) if reads_hidden(expr, visible) => Shown::Hidden,
                    Ok(program) => text_of(&program, &outputs).map_or(Shown::Unknown, Shown::Text),
                }
            }
        };
        match (out.last_mut(), shown) {
            (Some(Shown::Text(before)), Shown::Text(more)) => before.push_str(&more),
            (_, shown) => out.push(shown),
        }
    }
    out
}

/// Whether `expr` may read a value kept from the person: one it names, or
/// any of a resource, or of all, that it reads whole or by a key it
/// computes.
fn reads_hidden(expr: &str, visible: &Visible) -> bool {
    walk(expr, false)
        .into_iter()
        .filter(|r| r.root == ROOT)
        .any(|read| {
            let mut path = read.path.into_iter().flatten();
            let (resource, key) = (path.next(), path.next());
            visible
                .iter()
                .filter(|(name, _)| resource.as_ref().is_none_or(|r| r == *name))
                .filter_map(|(_, keys)| keys.as_ref())
                .flatten()
                .any(|(name, value)| value.is_none() && key.as_ref().is_none_or(|k| k == name))
        })
}

/// Everything wrong with `text` over the outputs of `resources`, in bytes
/// of `text`.
pub fn faults(text: &str, resources: &Resources) -> Vec<Fault> {
    let mut out = Vec::new();
    for piece in pieces(text) {
        let Piece::Expression {
            whole,
            body,
            closed,
        } = piece
        else {
            continue;
        };
        if !closed {
            out.push(Fault {
                kind: FaultKind::Unclosed,
                span: whole.start..body.start,
            });
            continue;
        }
        for fault in compile(&text[body.clone()], resources)
            .err()
            .into_iter()
            .flatten()
        {
            let span = match fault.kind {
                FaultKind::Empty => whole.clone(),
                _ => body.start + fault.span.start..body.start + fault.span.end,
            };
            out.push(Fault {
                kind: fault.kind,
                span,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resources() -> Resources {
        let keys = |keys: &[&str]| Some(keys.iter().map(|&k| k.to_owned()).collect());
        BTreeMap::from([
            ("db".to_owned(), keys(&["host", "port", "ca.crt"])),
            ("cache".to_owned(), None),
        ])
    }

    /// Each fault of `text`, with the part of it the fault is in.
    fn found(text: &str) -> Vec<(FaultKind, &str)> {
        faults(text, &resources())
            .into_iter()
            .map(|f| (f.kind, &text[f.span]))
            .collect()
    }

    #[test]
    fn a_text_is_its_expressions_its_escapes_and_the_text_around_them() {
        assert_eq!(
            pieces("é ${HOME} $${{ x ${{ {'}}': 1} }}!"),
            [
                Piece::Plain(0..11),
                Piece::Escaped(11..15),
                Piece::Plain(15..18),
                Piece::Expression {
                    whole: 18..34,
                    body: 21..32,
                    closed: true
                },
                Piece::Plain(34..35),
            ]
        );
        assert_eq!(
            pieces("${{ deps.db['x }}"),
            [Piece::Expression {
                whole: 0..17,
                body: 3..17,
                closed: false
            }]
        );
        assert_eq!(pieces(""), []);
    }

    #[test]
    fn a_text_that_expands_has_no_fault() {
        for text in [
            "plain",
            "$${{ nothing }}",
            "${{ deps.db.host }}:${{ deps.db['ca.crt'] }}",
            "${{ int(deps.db.port) + 1 }}",
            "${{ size(deps) }}",
            "${{ deps.map(n, n).join(',') }}",
        ] {
            assert_eq!(found(text), [], "{text}");
        }
    }

    #[test]
    fn each_fault_is_found_where_it_is() {
        let output = |key: &str| FaultKind::Output {
            resource: "db".to_owned(),
            key: key.to_owned(),
        };
        assert_eq!(
            found("é ${{ deps.db.hots }} ${{ deps.queue.uri + deps.db['x'] }}"),
            [
                (output("hots"), "deps.db.hots"),
                (FaultKind::Resource("queue".to_owned()), "deps.queue.uri"),
                (output("x"), "deps.db['x']"),
            ]
        );
        assert_eq!(
            found("${{ deps.cache.host }}"),
            [(FaultKind::Unknown("cache".to_owned()), "deps.cache.host")]
        );
        assert_eq!(
            found("${{ params.size }}"),
            [(FaultKind::Name("params".to_owned()), "params.size")]
        );
        assert_eq!(found("a ${{ deps.db"), [(FaultKind::Unclosed, "${{")]);
        assert_eq!(found("a ${{  }}"), [(FaultKind::Empty, "${{  }}")]);
        assert_eq!(found("${{ deps.db }}"), [(FaultKind::NotText, "deps.db")]);
        for text in [
            "${{ deps.db.host + 1 }}",
            "${{ deps.db.host. }}",
            "${{ nope(deps.db.host) }}",
        ] {
            let found = found(text);
            assert!(
                matches!(found.as_slice(), [(FaultKind::Invalid(_), _), ..]),
                "{text}: {found:?}"
            );
        }
        // A resource whose outputs are not known does not hide what else is
        // wrong.
        let both = found("${{ deps.cache.port + 1 }}");
        assert!(
            matches!(
                both.as_slice(),
                [(FaultKind::Unknown(_), _), (FaultKind::Invalid(_), _)]
            ),
            "{both:?}"
        );
    }

    #[test]
    fn a_preview_shows_what_the_person_may_see_and_hides_the_rest() {
        let visible: Visible = BTreeMap::from([
            (
                "db".to_owned(),
                Some(BTreeMap::from([
                    ("host".to_owned(), Some("orders".to_owned())),
                    ("port".to_owned(), Some("5432".to_owned())),
                    ("password".to_owned(), None),
                ])),
            ),
            ("cache".to_owned(), None),
        ]);
        let text = |t: &str| Shown::Text(t.to_owned());
        assert_eq!(
            preview(
                "pg://${{ deps.db.password }}@${{ deps.db.host }}:${{ int(deps.db.port) + 1 }}/$${{",
                &visible
            ),
            [text("pg://"), Shown::Hidden, text("@orders:5433/${{")]
        );
        // One that may read a hidden value is hidden, however it reads it.
        for hidden in [
            "deps.db['password']",
            "deps.db.password == 'x'",
            "size(deps.db)",
            "deps.db['pass' + 'word']",
            "cel.bind(d, deps, d.db.password)",
            "deps.map(n, n).join(',')",
        ] {
            let shown = preview(&format!("${{{{ {hidden} }}}}"), &visible);
            assert_eq!(shown, [Shown::Hidden], "{hidden}");
        }
        for unknown in [
            "deps.cache.host",
            "deps.db.nope",
            "1 +",
            "int(deps.db.host)",
        ] {
            let shown = preview(&format!("${{{{ {unknown} }}}}"), &visible);
            assert_eq!(shown, [Shown::Unknown], "{unknown}");
        }
    }
}
