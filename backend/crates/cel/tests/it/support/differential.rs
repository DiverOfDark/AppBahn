//! The differential suite's input: each corpus expression with the value the
//! engine gave it, as a validation rule a Kubernetes API server checks, and
//! the schema and object the rules run on.

use serde_json::{Value as Json, json};

use super::corpus::Corpus;

/// The file `tests/e2e/rendering/` reads: each environment's schema and
/// object once, and one rule per value; the test installs a CRD per rule.
pub fn build(corpus: &Corpus) -> Result<Json, String> {
    let mut environments = serde_json::Map::new();
    let mut rules = Vec::new();
    for (env_name, environment) in &corpus.environments {
        let vars: Vec<&str> = environment.vars.keys().map(String::as_str).collect();
        for (case, _) in corpus.values().filter(|(c, _)| c.env == *env_name) {
            let program = environment
                .env
                .compile(&case.expr)
                .map_err(|e| format!("{}: {e}", case.name))?;
            let value = program
                .eval(&environment.bindings)
                .map_err(|e| format!("{}: {e}", case.name))?;
            // The rule sees the object as `self`, with one field per variable.
            rules.push(json!({
                "environment": env_name,
                "rule": format!("({}) == {value}", on_self(&case.expr, &vars)),
                "message": format!("{} / {}: {} gave {value}", case.file, case.name, case.expr),
            }));
        }
        let properties: serde_json::Map<String, Json> = environment
            .vars
            .iter()
            .map(|(k, v)| {
                let schema = if v.resource {
                    mark_embedded(v.schema.clone())
                } else {
                    v.schema.clone()
                };
                (k.clone(), bounded(schema))
            })
            .collect();
        let object: serde_json::Map<String, Json> = environment
            .vars
            .iter()
            .map(|(k, v)| (k.clone(), v.json.clone()))
            .collect();
        environments.insert(
            env_name.clone(),
            json!({
                "schema": { "type": "object", "properties": properties },
                "object": object,
            }),
        );
    }
    Ok(json!({ "engine": "appbahn-cel", "environments": environments, "rules": rules }))
}

/// A CRD's root schema as a property of another object: marked as an
/// embedded resource, so the API server types its metadata as at a root.
fn mark_embedded(mut schema: Json) -> Json {
    if let Some(o) = schema.as_object_mut() {
        o.insert("x-kubernetes-embedded-resource".into(), Json::Bool(true));
        if let Some(Json::Object(props)) = o.get_mut("properties") {
            props.remove("metadata");
        }
    }
    schema
}

/// A schema with a bound on every list, map and string that has none. The
/// API server estimates a rule's cost from these bounds and refuses rules
/// over unbounded collections; the bounds change no value the corpus reads.
/// Descriptions go, as no rule reads them.
fn bounded(mut schema: Json) -> Json {
    if let Some(o) = schema.as_object_mut() {
        o.remove("description");
        match o.get("type").and_then(Json::as_str) {
            Some("array") => {
                o.entry("maxItems").or_insert(json!(16));
            }
            Some("string") if !o.contains_key("format") && !o.contains_key("enum") => {
                o.entry("maxLength").or_insert(json!(256));
            }
            Some("object") if o.get("additionalProperties").is_some_and(Json::is_object) => {
                o.entry("maxProperties").or_insert(json!(16));
            }
            _ => {}
        }
        for key in ["items", "additionalProperties"] {
            if let Some(sub) = o.get_mut(key).filter(|s| s.is_object()) {
                *sub = bounded(sub.take());
            }
        }
        if let Some(Json::Object(props)) = o.get_mut("properties") {
            for sub in props.values_mut() {
                *sub = bounded(sub.take());
            }
        }
    }
    schema
}

/// The expression with each variable read as a field of `self`: Kubernetes
/// validation rules have no other variables, and no `cel.bind`.
fn on_self(expr: &str, vars: &[&str]) -> String {
    let b = expr.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut after_dot = false;
    while i < b.len() {
        let c = b[i];
        if c == b'\'' || c == b'"' {
            let start = i;
            let triple = b[i..].starts_with(&[c, c, c]);
            i += if triple { 3 } else { 1 };
            while i < b.len() {
                if b[i] == b'\\' {
                    i += 2;
                } else if triple && b[i..].starts_with(&[c, c, c]) {
                    i += 3;
                    break;
                } else if !triple && b[i] == c {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            out.push_str(&expr[start..i.min(b.len())]);
            after_dot = false;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &expr[start..i];
            if !after_dot && vars.contains(&word) {
                out.push_str("self.");
            }
            out.push_str(word);
            after_dot = false;
        } else {
            if !c.is_ascii_whitespace() && c != b'?' {
                after_dot = c == b'.';
            }
            out.push(c as char);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::on_self;

    #[test]
    fn variables_become_fields_of_self() {
        assert_eq!(
            on_self(
                "params.db + db.?status.x + 'params' + c.params",
                &["params", "db"]
            ),
            "self.params.db + self.db.?status.x + 'params' + c.params"
        );
    }
}
