//! Whether a template's new version keeps its kind compatible with the
//! instances that exist: a generated kind has one API version, so it may
//! only grow. New optional fields and wider limits are fine; removing a
//! field, changing its type, narrowing an enum or a limit, or making a field
//! required is a breaking change, which needs a new kind.

use serde_json::Value;

/// The first breaking change from `old` to `new`, two parameter schemas, at
/// the path given: `None` when `new` only adds to `old`.
pub fn breaking(old: &Value, new: &Value, path: &str) -> Option<String> {
    let get = |s: &Value, k: &str| s.get(k).cloned();
    if get(old, "type") != get(new, "type") {
        return Some(format!("{path} changes its type"));
    }
    // A secret parameter's value is in the instance's parameters Secret, a
    // plain one's in its spec.
    let secret = appbahn_template::parameters::SECRET_KEYWORD;
    if get(old, secret) != get(new, secret) {
        return Some(format!("{path} changes {secret}"));
    }
    for flag in [
        "x-kubernetes-int-or-string",
        "x-kubernetes-preserve-unknown-fields",
        "nullable",
    ] {
        if old.get(flag) == Some(&Value::Bool(true)) && new.get(flag) != Some(&Value::Bool(true)) {
            return Some(format!("{path} drops {flag}"));
        }
    }
    for key in [
        "pattern",
        "format",
        "multipleOf",
        "x-kubernetes-list-type",
        "x-kubernetes-map-type",
    ] {
        if new.get(key).is_some() && old.get(key) != new.get(key) {
            return Some(format!("{path} changes {key}"));
        }
    }
    if old.get("x-kubernetes-list-map-keys") != new.get("x-kubernetes-list-map-keys") {
        return Some(format!("{path} changes x-kubernetes-list-map-keys"));
    }
    // A lower bound may only go down, an upper bound only up.
    for (key, lower) in [
        ("minimum", true),
        ("minLength", true),
        ("minItems", true),
        ("minProperties", true),
        ("maximum", false),
        ("maxLength", false),
        ("maxItems", false),
        ("maxProperties", false),
    ] {
        let (o, n) = (
            old.get(key).and_then(Value::as_f64),
            new.get(key).and_then(Value::as_f64),
        );
        let narrower = match (o, n) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(o), Some(n)) => {
                if lower {
                    n > o
                } else {
                    n < o
                }
            }
        };
        if narrower {
            return Some(format!("{path} narrows {key}"));
        }
    }
    for key in ["exclusiveMinimum", "exclusiveMaximum"] {
        if new.get(key) == Some(&Value::Bool(true)) && old.get(key) != Some(&Value::Bool(true)) {
            return Some(format!("{path} adds {key}"));
        }
    }
    if let Some(new_enum) = new.get("enum").and_then(Value::as_array) {
        match old.get("enum").and_then(Value::as_array) {
            None => return Some(format!("{path} adds an enum")),
            Some(old_enum) => {
                if let Some(gone) = old_enum.iter().find(|v| !new_enum.contains(v)) {
                    return Some(format!("{path} drops {gone} from its enum"));
                }
            }
        }
    }
    let required = |s: &Value| -> Vec<Value> {
        s.get("required")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let old_required = required(old);
    if let Some(added) = required(new).iter().find(|r| !old_required.contains(r)) {
        return Some(format!("{path} makes {added} required"));
    }
    let empty = serde_json::Map::new();
    let props = |s: &Value| {
        s.get("properties")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(|| empty.clone())
    };
    let new_props = props(new);
    for (name, old_prop) in &props(old) {
        let child = format!("{path}.{name}");
        match new_props.get(name) {
            None => return Some(format!("{child} is removed")),
            Some(new_prop) => {
                if let Some(b) = breaking(old_prop, new_prop, &child) {
                    return Some(b);
                }
            }
        }
    }
    for key in ["items", "additionalProperties"] {
        match (old.get(key), new.get(key)) {
            (Some(o), Some(n)) => {
                if let Some(b) = breaking(o, n, &format!("{path}.{key}")) {
                    return Some(b);
                }
            }
            (Some(_), None) => return Some(format!("{path} drops {key}")),
            (None, Some(_)) if key == "additionalProperties" => {
                return Some(format!("{path} adds {key}"));
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema(props: Value) -> Value {
        json!({"type": "object", "properties": props})
    }

    #[test]
    fn adding_an_optional_field_or_widening_is_compatible() {
        let old = schema(json!({
            "size": {"type": "string", "enum": ["small"]},
            "replicas": {"type": "integer", "minimum": 2, "maximum": 5},
        }));
        let new = schema(json!({
            "size": {"type": "string", "enum": ["small", "large"], "default": "small", "description": "How big."},
            "replicas": {"type": "integer", "minimum": 1},
            "storage": {"type": "string"},
        }));
        assert_eq!(breaking(&old, &new, "parameters"), None);
    }

    #[test]
    fn removing_retyping_narrowing_or_requiring_breaks() {
        let old = schema(json!({
            "size": {"type": "string", "enum": ["small", "large"]},
            "replicas": {"type": "integer", "maximum": 5},
            "tags": {"type": "array", "items": {"type": "string"}},
        }));
        let cases = [
            (
                json!({"replicas": {"type": "integer", "maximum": 5}, "tags": {"type": "array", "items": {"type": "string"}}}),
                "parameters.size is removed",
            ),
            (
                json!({"size": {"type": "integer"}, "replicas": {"type": "integer", "maximum": 5}, "tags": {"type": "array", "items": {"type": "string"}}}),
                "parameters.size changes its type",
            ),
            (
                json!({"size": {"type": "string", "enum": ["small"]}, "replicas": {"type": "integer", "maximum": 5}, "tags": {"type": "array", "items": {"type": "string"}}}),
                "drops \"large\"",
            ),
            (
                json!({"size": {"type": "string", "enum": ["small", "large"]}, "replicas": {"type": "integer", "maximum": 3}, "tags": {"type": "array", "items": {"type": "string"}}}),
                "narrows maximum",
            ),
            (
                json!({"size": {"type": "string", "enum": ["small", "large"]}, "replicas": {"type": "integer", "maximum": 5}, "tags": {"type": "array", "items": {"type": "integer"}}}),
                "parameters.tags.items changes its type",
            ),
            (
                json!({"size": {"type": "string", "enum": ["small", "large"], "x-appbahn-secret": true}, "replicas": {"type": "integer", "maximum": 5}, "tags": {"type": "array", "items": {"type": "string"}}}),
                "parameters.size changes x-appbahn-secret",
            ),
        ];
        for (props, expected) in cases {
            let found = breaking(&old, &schema(props), "parameters").expect("a breaking change");
            assert!(found.contains(expected), "{found}");
        }
        let mut required = old.clone();
        required["required"] = json!(["size"]);
        let found = breaking(&old, &required, "parameters").expect("a breaking change");
        assert!(found.contains("makes \"size\" required"), "{found}");
    }
}
