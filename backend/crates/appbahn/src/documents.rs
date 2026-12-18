//! YAML files of Kubernetes objects, read with where each field is, so a
//! fault found in an object can be shown as `<file>:<line>:<column>`.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use appbahn_template::Step;
use kube::Resource;
use serde_json::Value;
use serde_saphyr::granit_parser::{Event, Parser, Span};

/// A place in a file: 1-based line and column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    fn of(span: &Span) -> Position {
        Position {
            line: span.start.line(),
            column: span.start.col() + 1,
        }
    }
}

/// A fault at a place in a file, shown as `<file>:<line>:<column>: <message>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub file: PathBuf,
    pub at: Position,
    pub message: String,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}",
            self.file.display(),
            self.at.line,
            self.at.column,
            self.message
        )
    }
}

/// One document of a file: its value, and where each of its fields is.
#[derive(Clone, Debug)]
pub struct Document {
    pub file: PathBuf,
    pub value: Value,
    /// Each field's position, by its path from the document's root: a
    /// scalar's value, or the key of a map or list.
    positions: HashMap<Vec<Step>, Position>,
}

impl Document {
    /// Whether the value is an object of the kind `K`.
    pub fn is<K: Resource<DynamicType = ()>>(&self) -> bool {
        self.value["apiVersion"] == *K::api_version(&()) && self.value["kind"] == *K::kind(&())
    }

    /// Where the field at `path` is, or the nearest field around it that
    /// the file has.
    pub fn position(&self, path: &[Step]) -> Position {
        (0..=path.len())
            .rev()
            .find_map(|n| self.positions.get(&path[..n]).copied())
            .unwrap_or(Position { line: 1, column: 1 })
    }

    /// A fault at the field at `path`.
    pub fn fault(&self, path: &[Step], message: impl Into<String>) -> Fault {
        Fault {
            file: self.file.clone(),
            at: self.position(path),
            message: message.into(),
        }
    }
}

/// Reads the documents of a YAML file; empty documents are skipped.
pub fn read(file: &Path) -> Result<Vec<Document>, Fault> {
    let text = std::fs::read_to_string(file).map_err(|e| Fault {
        file: file.to_owned(),
        at: Position { line: 1, column: 1 },
        message: format!("cannot read the file: {e}"),
    })?;
    parse(file, &text)
}

/// The documents of YAML text, read from `file`.
pub fn parse(file: &Path, text: &str) -> Result<Vec<Document>, Fault> {
    let options = serde_saphyr::options! { with_snippet: false };
    let values: Vec<Value> =
        serde_saphyr::from_multiple_with_options(text, options).map_err(|e| {
            let at = e
                .location()
                .map_or(Position { line: 1, column: 1 }, |l| Position {
                    line: usize::try_from(l.line()).unwrap_or(1),
                    column: usize::try_from(l.column()).unwrap_or(1),
                });
            Fault {
                file: file.to_owned(),
                at,
                message: format!("not valid YAML: {e}"),
            }
        })?;
    let mut positions = positions(text);
    if positions.len() != values.len() {
        positions = vec![HashMap::new(); values.len()];
    }
    Ok(values
        .into_iter()
        .zip(positions)
        .map(|(value, positions)| Document {
            file: file.to_owned(),
            value,
            positions,
        })
        .collect())
}

/// The positions of the fields of each document that is not empty.
fn positions(text: &str) -> Vec<HashMap<Vec<Step>, Position>> {
    let mut events = Parser::new_from_str(text)
        .filter_map(Result::ok)
        .filter(|(e, _)| {
            matches!(
                e,
                Event::DocumentStart(..)
                    | Event::DocumentEnd
                    | Event::Scalar(..)
                    | Event::Alias(_)
                    | Event::SequenceStart(..)
                    | Event::SequenceEnd
                    | Event::MappingStart(..)
                    | Event::MappingEnd
            )
        });
    let mut out = Vec::new();
    while let Some((event, _)) = events.next() {
        if !matches!(event, Event::DocumentStart(..)) {
            continue;
        }
        let Some(root) = events.next() else { break };
        if matches!(root.0, Event::DocumentEnd) {
            continue;
        }
        if is_null(&root.0) {
            continue;
        }
        let mut found = HashMap::new();
        node(&mut events, root, &mut Vec::new(), None, &mut found);
        out.push(found);
    }
    out
}

/// Whether a document's root is null, which reading skips.
fn is_null(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Scalar(value, serde_saphyr::granit_parser::ScalarStyle::Plain, _, None)
            if ["", "~", "null", "Null", "NULL"].contains(&value.as_ref())
    )
}

/// Records the node that starts with `first`, at `path`, and its children.
/// A map or list is at `key`, the key it is the value of, when it has one.
fn node<'a>(
    events: &mut impl Iterator<Item = (Event<'a>, Span)>,
    first: (Event<'a>, Span),
    path: &mut Vec<Step>,
    key: Option<Position>,
    out: &mut HashMap<Vec<Step>, Position>,
) {
    let (event, span) = first;
    let here = Position::of(&span);
    match event {
        Event::MappingStart(..) => {
            out.insert(path.clone(), key.unwrap_or(here));
            while let Some(next) = events.next() {
                if matches!(next.0, Event::MappingEnd) {
                    break;
                }
                let key_at = Position::of(&next.1);
                let name = match &next.0 {
                    Event::Scalar(name, ..) => Some(name.to_string()),
                    _ => {
                        // A key that is a map or a list: skip it.
                        node(events, next, &mut Vec::new(), None, &mut HashMap::new());
                        None
                    }
                };
                let Some(value) = events.next() else { break };
                match name {
                    Some(name) => {
                        path.push(Step::Key(name));
                        node(events, value, path, Some(key_at), out);
                        path.pop();
                    }
                    None => node(events, value, &mut Vec::new(), None, &mut HashMap::new()),
                }
            }
        }
        Event::SequenceStart(..) => {
            out.insert(path.clone(), key.unwrap_or(here));
            let mut index = 0;
            while let Some(next) = events.next() {
                if matches!(next.0, Event::SequenceEnd) {
                    break;
                }
                path.push(Step::Index(index));
                node(events, next, path, None, out);
                path.pop();
                index += 1;
            }
        }
        _ => {
            out.insert(path.clone(), here);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(document: &Document, path: &[Step]) -> (usize, usize) {
        let p = document.position(path);
        (p.line, p.column)
    }

    fn key(k: &str) -> Step {
        Step::Key(k.to_owned())
    }

    #[test]
    fn fields_are_found_by_path_in_each_document() {
        let text = "\
# a comment
kind: A
spec:
  data:
    size: ${params.size}
  list:
    - first
    - name: second
---
---
kind: B
flow: {a: [1, 2]}
";
        let documents = parse(Path::new("t.yaml"), text).expect("documents");
        assert_eq!(documents.len(), 2, "the empty document is skipped");
        let a = &documents[0];
        assert_eq!(a.value["spec"]["data"]["size"], "${params.size}");
        assert_eq!(at(a, &[key("kind")]), (2, 7));
        assert_eq!(at(a, &[key("spec")]), (3, 1), "a map is at its key");
        assert_eq!(at(a, &[key("spec"), key("data"), key("size")]), (5, 11));
        assert_eq!(at(a, &[key("spec"), key("list"), Step::Index(0)]), (7, 7));
        assert_eq!(
            at(a, &[key("spec"), key("list"), Step::Index(1), key("name")]),
            (8, 13)
        );
        assert_eq!(
            at(
                a,
                &[key("spec"), key("data"), key("missing"), key("deeper")]
            ),
            (4, 3),
            "a missing field is shown at the nearest one around it"
        );
        let b = &documents[1];
        assert_eq!(at(b, &[key("kind")]), (11, 7));
        assert_eq!(at(b, &[key("flow"), key("a"), Step::Index(1)]), (12, 15));
    }

    #[test]
    fn invalid_yaml_is_a_fault_at_its_place() {
        let fault = parse(Path::new("t.yaml"), "a: [1, 2\nb: c\n").expect_err("invalid");
        assert_eq!(fault.file, Path::new("t.yaml"));
        assert!(fault.to_string().starts_with("t.yaml:"), "{fault}");
        assert!(fault.message.starts_with("not valid YAML"), "{fault}");
    }
}
