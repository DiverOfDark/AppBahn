//! Paths to a field of an object, as a template's `yields:` lists them:
//! names joined by dots, and map keys that are not names in brackets and
//! quotes, such as `metadata.annotations['example.com/owner']`; and paths
//! into a document that may pass through lists, such as where in a template
//! a fault is: `manifests[0].template.data.size`.

use std::fmt;
use std::fmt::Write as _;

use serde_json::{Map, Value};

/// A path to a field, from the object's root.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FieldPath(Vec<String>);

impl FieldPath {
    /// Parses a path such as `spec.replicas` or
    /// `spec.template.metadata.annotations['kubectl.kubernetes.io/restartedAt']`.
    pub fn parse(text: &str) -> Result<FieldPath, String> {
        let bad = |why: &str| Err(format!("{text:?} is not a field path: {why}"));
        let mut segments = Vec::new();
        let mut rest = text;
        loop {
            if let Some(quoted) = rest.strip_prefix('[') {
                let Some(quote @ ('\'' | '"')) = quoted.chars().next() else {
                    return bad("a key in brackets must be quoted");
                };
                let body = &quoted[1..];
                let Some(end) = body.find(quote) else {
                    return bad("a quoted key is not closed");
                };
                if end == 0 {
                    return bad("a key is empty");
                }
                segments.push(body[..end].to_owned());
                let Some(after) = body[end + 1..].strip_prefix(']') else {
                    return bad("a quoted key is not followed by ]");
                };
                rest = after;
            } else {
                let end = rest.find(['.', '[']).unwrap_or(rest.len());
                let name = &rest[..end];
                if !is_name(name) {
                    return bad("a name has letters, digits, _ and - only");
                }
                segments.push(name.to_owned());
                rest = &rest[end..];
            }
            if rest.is_empty() {
                return Ok(FieldPath(segments));
            }
            if let Some(after) = rest.strip_prefix('.') {
                rest = after;
            } else if !rest.starts_with('[') {
                return bad("fields are joined by dots");
            }
        }
    }

    /// A path of these names.
    pub fn of(segments: &[&str]) -> FieldPath {
        FieldPath(segments.iter().map(|s| (*s).to_owned()).collect())
    }

    /// The names, from the root.
    pub fn segments(&self) -> &[String] {
        &self.0
    }

    /// The field's value in `object`, when it is there.
    pub fn get<'a>(&self, object: &'a Value) -> Option<&'a Value> {
        self.0.iter().try_fold(object, |v, key| v.get(key))
    }

    /// Sets the field in `object`, adding the maps on the way.
    pub fn set(&self, object: &mut Value, value: Value) {
        let Some((last, parents)) = self.0.split_last() else {
            return;
        };
        let mut at = object;
        for key in parents {
            if !at.is_object() {
                *at = Value::Object(Map::new());
            }
            at = at
                .as_object_mut()
                .expect("an object")
                .entry(key.clone())
                .or_insert_with(|| Value::Object(Map::new()));
        }
        if !at.is_object() {
            *at = Value::Object(Map::new());
        }
        at.as_object_mut()
            .expect("an object")
            .insert(last.clone(), value);
    }

    /// Removes the field from `object`, and returns its value.
    pub fn remove(&self, object: &mut Value) -> Option<Value> {
        let (last, parents) = self.0.split_last()?;
        let mut at = object;
        for key in parents {
            at = at.get_mut(key)?;
        }
        at.as_object_mut()?.remove(last)
    }
}

impl fmt::Display for FieldPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&show(&self.0.iter().map(Step::from).collect::<Vec<_>>()))
    }
}

/// Whether a key is written as a name, after a dot, rather than quoted.
fn is_name(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// One step of a path into a document: a field or key, or a list's index.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    Key(String),
    Index(usize),
}

impl From<&str> for Step {
    fn from(key: &str) -> Step {
        Step::Key(key.to_owned())
    }
}

impl From<&String> for Step {
    fn from(key: &String) -> Step {
        Step::Key(key.clone())
    }
}

impl From<usize> for Step {
    fn from(index: usize) -> Step {
        Step::Index(index)
    }
}

/// A path of steps, each given as a key or an index:
/// `at!["manifests", 0, "id"]`.
macro_rules! at {
    ($($step:expr),* $(,)?) => {
        vec![$($crate::path::Step::from($step)),*]
    };
}
pub(crate) use at;

/// A path of steps as text: `manifests[0].template.metadata.annotations['example.com/x']`.
pub fn show(path: &[Step]) -> String {
    let mut out = String::new();
    for step in path {
        match step {
            Step::Key(k) if is_name(k) => {
                if !out.is_empty() {
                    out.push('.');
                }
                out.push_str(k);
            }
            Step::Key(k) => {
                let _ = write!(out, "['{k}']");
            }
            Step::Index(i) => {
                let _ = write!(out, "[{i}]");
            }
        }
    }
    out
}

/// Every string in `value` that holds an expression, with its path.
pub(crate) fn strings(value: &Value) -> Vec<(Vec<Step>, String)> {
    fn collect(value: &Value, path: &mut Vec<Step>, out: &mut Vec<(Vec<Step>, String)>) {
        match value {
            Value::String(s) if s.contains("${") => out.push((path.clone(), s.clone())),
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    path.push(Step::Index(i));
                    collect(item, path, out);
                    path.pop();
                }
            }
            Value::Object(map) => {
                for (key, item) in map {
                    path.push(Step::Key(key.clone()));
                    collect(item, path, out);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    collect(value, &mut Vec::new(), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_path_of_steps_shows_keys_that_are_not_names_quoted() {
        let path: Vec<Step> = at![
            "manifests",
            0,
            "template",
            "metadata",
            "annotations",
            "example.com/x"
        ];
        assert_eq!(
            show(&path),
            "manifests[0].template.metadata.annotations['example.com/x']"
        );
        assert_eq!(show(&[]), "");
    }

    #[test]
    fn paths_parse_with_dots_and_quoted_keys() {
        let path = FieldPath::parse("metadata.annotations['example.com/owner']").expect("a path");
        assert_eq!(
            path,
            FieldPath::of(&["metadata", "annotations", "example.com/owner"])
        );
        assert_eq!(
            path.to_string(),
            "metadata.annotations['example.com/owner']"
        );
        assert_eq!(
            FieldPath::parse("spec[\"a.b\"].c").expect("a path"),
            FieldPath::of(&["spec", "a.b", "c"])
        );
        for bad in [
            "", "spec.", ".spec", "spec..x", "spec[x]", "spec['x'", "spec['']", "a b",
        ] {
            assert!(FieldPath::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_path_gets_sets_and_removes_a_field() {
        let mut object = json!({"spec": {"replicas": 3}});
        let replicas = FieldPath::of(&["spec", "replicas"]);
        assert_eq!(replicas.get(&object), Some(&json!(3)));
        let note = FieldPath::of(&["metadata", "annotations", "x/y"]);
        note.set(&mut object, json!("z"));
        assert_eq!(object["metadata"]["annotations"]["x/y"], "z");
        assert_eq!(replicas.remove(&mut object), Some(json!(3)));
        assert_eq!(object["spec"], json!({}));
        assert_eq!(
            FieldPath::of(&["nothing", "here"]).remove(&mut object),
            None
        );
    }
}
