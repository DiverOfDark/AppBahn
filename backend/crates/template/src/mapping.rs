//! Values an instance computes from the resources it uses, and a digest of
//! values.
//!
//! `expand(map)` takes a map of strings, such as an app's environment
//! variables, and gives it back with each value expanded: every
//! `${{ … }}` in it is a CEL expression that reads only the outputs of the
//! resources the instance uses, as `deps.<name>.<key>` or
//! `deps.<name>['ca.crt']`, and is replaced by its value. Text outside
//! `${{ }}` is kept as it is, so `${HOME}` stays; `$${{` writes a literal
//! `${{`. A value that reads a resource with no outputs yet makes the
//! render wait for it; one that reads what is not there fails, naming its
//! key. Its result may hold any output, so it counts as secret.
//!
//! `digest(x)` gives the SHA-256 of a value, as hex. It shows nothing of
//! the value, so it is not secret: a pod template that carries the digest
//! of the values it reads rolls out when one changes.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use appbahn_cel::{Bindings, Env, EnvError, Function, Type, Value as Cel};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::check::roots;
use crate::secrets;
use crate::slots::DEPS;

/// The function that expands a map's values.
pub const EXPAND_FUNCTION: &str = "expand";

/// The function that gives a value's digest.
pub const DIGEST_FUNCTION: &str = "digest";

/// Opens an expression in a value `expand` takes.
const OPEN: &str = "${{";

/// Writes a literal [`OPEN`].
const ESCAPED: &str = "$${{";

/// `env` with `expand` and `digest`.
pub(crate) fn with_functions(env: Env) -> Result<Env, EnvError> {
    let text = || Type::Map(Box::new(Type::String), Box::new(Type::String));
    env.with_bound_function(EXPAND_FUNCTION, vec![text()], text())?
        .with_function(
            DIGEST_FUNCTION,
            vec![Type::Dyn],
            Type::String,
            Arc::new(|args| {
                let value = args
                    .first()
                    .ok_or_else(|| "it takes one value".to_owned())?;
                let json = value
                    .to_json()
                    .map_err(|_| "this value has no digest".to_owned())?;
                Ok(Cel::String(digest(&json)))
            }),
        )
}

/// The SHA-256 of a value's JSON, whose maps are written in the order of
/// their keys, as hex.
pub fn digest(value: &Value) -> String {
    let hash = Sha256::digest(serde_json::to_vec(value).unwrap_or_default());
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `expr` is one call of `digest`, so its value shows nothing of
/// what it reads.
pub(crate) fn is_digest(expr: &str) -> bool {
    let Some(inner) = expr.trim().strip_prefix(DIGEST_FUNCTION) else {
        return false;
    };
    let Some(args) = inner.trim_start().strip_prefix('(') else {
        return false;
    };
    // The parenthesis that closes the call is the expression's last.
    let mut depth = 0usize;
    let mut chars = args.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\'' | '"' => {
                while let Some((_, d)) = chars.next() {
                    if d == '\\' {
                        chars.next();
                    } else if d == c {
                        break;
                    }
                }
            }
            '(' => depth += 1,
            ')' if depth == 0 => return args[i + 1..].trim().is_empty(),
            ')' => depth -= 1,
            _ => {}
        }
    }
    false
}

thread_local! {
    /// The resource an `expand` of the evaluation running on this thread
    /// waits for, as it has no outputs yet.
    static WAITING: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The resource the last failed `expand` on this thread waits for, if it
/// failed for that; it is cleared.
pub(crate) fn take_waiting() -> Option<String> {
    WAITING.with(|w| w.borrow_mut().take())
}

/// Binds `expand` for an evaluation, with the outputs of the resources
/// `deps` holds.
pub(crate) fn bind(bindings: &mut Bindings, deps: &Value) {
    let given = given(deps);
    let expand: Function = Arc::new(move |args| {
        let Some(Cel::Map(entries)) = args.first() else {
            return Err("it takes a map of strings".to_owned());
        };
        let mut out = BTreeMap::new();
        for (key, text) in entries {
            let key = match key {
                appbahn_cel::Key::String(k) => k.clone(),
                other => format!("{other:?}"),
            };
            let Cel::String(text) = text else {
                return Err(format!("{key}: the value is not a string"));
            };
            match expand(&given, text) {
                Ok(value) => {
                    out.insert(appbahn_cel::Key::String(key), Cel::String(value));
                }
                Err(Fault::Waiting(dep)) => {
                    WAITING.with(|w| *w.borrow_mut() = Some(dep.clone()));
                    return Err(format!(
                        "{key} waits for the outputs of the resource {dep:?}"
                    ));
                }
                Err(Fault::Failed(message)) => return Err(format!("{key}: {message}")),
            }
        }
        Ok(Cel::Map(out))
    });
    bindings.insert_function(EXPAND_FUNCTION, expand);
}

/// The outputs of each resource in `deps`, by its name; `None` for one
/// that has none yet.
fn given(deps: &Value) -> BTreeMap<String, Option<BTreeMap<String, String>>> {
    deps.as_object()
        .into_iter()
        .flatten()
        .filter(|(_, one)| one.get("bindingSecret").is_some())
        .map(|(dep, one)| {
            let outputs = one.get("outputs").and_then(Value::as_object).map(|o| {
                o.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                    .collect()
            });
            (dep.clone(), outputs)
        })
        .collect()
}

/// Why a value does not expand.
#[derive(Debug, PartialEq, Eq)]
enum Fault {
    /// It reads this resource, which has no outputs yet.
    Waiting(String),
    /// It cannot expand, for this reason.
    Failed(String),
}

/// One part of a value: text as it is, or an expression.
#[derive(Debug, PartialEq, Eq)]
enum Part<'a> {
    Text(String),
    Expr(&'a str),
}

/// The parts of `text`: its expressions, each the inside of `${{ … }}`,
/// and the text around them, with each `$${{` written as `${{`.
fn parts(text: &str) -> Result<Vec<Part<'_>>, String> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    loop {
        let open = rest.find(OPEN);
        let escaped = rest.find(ESCAPED);
        match (open, escaped) {
            (_, Some(e)) if open.is_none_or(|o| e < o) => {
                plain.push_str(&rest[..e]);
                plain.push_str(OPEN);
                rest = &rest[e + ESCAPED.len()..];
            }
            (Some(o), _) => {
                plain.push_str(&rest[..o]);
                let body = &rest[o + OPEN.len()..];
                let end = close(body).ok_or_else(|| {
                    format!(
                        "{OPEN} at {} has no closing }}}}; for a literal {OPEN}, write {ESCAPED}",
                        text.len() - rest.len() + o
                    )
                })?;
                if !plain.is_empty() {
                    out.push(Part::Text(std::mem::take(&mut plain)));
                }
                let expr = &body[..end];
                if expr.trim().is_empty() {
                    return Err(format!(
                        "{OPEN} }}}} holds no expression; for a literal {OPEN}, write {ESCAPED}"
                    ));
                }
                out.push(Part::Expr(expr));
                rest = &body[end + 2..];
            }
            _ => {
                plain.push_str(rest);
                break;
            }
        }
    }
    if !plain.is_empty() {
        out.push(Part::Text(plain));
    }
    Ok(out)
}

/// Where the expression starting `body` ends: the `}}` outside quotes and
/// outside any braces it opens.
fn close(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            q @ (b'\'' | b'"') => {
                i += 1;
                while i < bytes.len() && bytes[i] != q {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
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

/// `text` with each expression replaced by its value, read from `given`.
/// Messages never show a value: any of them may be secret.
fn expand(
    given: &BTreeMap<String, Option<BTreeMap<String, String>>>,
    text: &str,
) -> Result<String, Fault> {
    let parts = parts(text).map_err(Fault::Failed)?;
    let keys = Type::Map(Box::new(Type::String), Box::new(Type::String));
    let ty = Type::Map(Box::new(Type::String), Box::new(keys));
    let mut out = String::new();
    for part in parts {
        let expr = match part {
            Part::Text(t) => {
                out.push_str(&t);
                continue;
            }
            Part::Expr(e) => e,
        };
        let shown = format!("{OPEN}{expr}}}}}");
        let others: Vec<String> = roots(expr).into_iter().filter(|r| r != DEPS).collect();
        if let Some(other) = others.first() {
            return Err(Fault::Failed(format!(
                "{shown} reads {other:?}; an expression here reads only the outputs of the resources in spec.dependencies, as deps.<name>.<key>"
            )));
        }
        for (_, path) in secrets::reads(expr).into_iter().filter(|(r, _)| *r == DEPS) {
            let Some(dep) = path.first() else { continue };
            match given.get(dep) {
                None => {
                    return Err(Fault::Failed(format!(
                        "{shown} reads the resource {dep:?}, which spec.dependencies does not list"
                    )));
                }
                Some(None) => return Err(Fault::Waiting(dep.clone())),
                Some(Some(outputs)) => {
                    if let Some(key) = path.get(1)
                        && !outputs.contains_key(key)
                    {
                        return Err(Fault::Failed(format!(
                            "{shown} reads the output {key:?} of the resource {dep:?}, which it does not have"
                        )));
                    }
                }
            }
        }
        let outputs: BTreeMap<&String, &BTreeMap<String, String>> = given
            .iter()
            .filter_map(|(dep, o)| Some((dep, o.as_ref()?)))
            .collect();
        let env =
            Env::new([(DEPS.to_owned(), ty.clone())]).map_err(|e| Fault::Failed(e.to_string()))?;
        let program = env.compile(expr).map_err(|e| {
            let faults: Vec<_> = e.issues().iter().map(|i| i.message().to_owned()).collect();
            Fault::Failed(format!("{shown}: {}", faults.join("; ")))
        })?;
        let deps = Cel::from_json(&ty, &json!(outputs))
            .map_err(|_| Fault::Failed("the outputs cannot be read".to_owned()))?;
        let value = program
            .eval(&Bindings::new().with(DEPS, deps))
            .map_err(|_| {
                Fault::Failed(format!(
                    "{shown} failed; the error is not shown because the expression reads outputs, which may be secret"
                ))
            })?;
        match value.to_json() {
            Ok(Value::String(s)) => out.push_str(&s),
            Ok(v @ (Value::Number(_) | Value::Bool(_))) => out.push_str(&v.to_string()),
            Ok(Value::Null) => {}
            _ => {
                return Err(Fault::Failed(format!(
                    "{shown} gives a list or a map, not text"
                )));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::reason;
    use crate::render::Problem;
    use crate::{Renderer, Secrets, check};
    use appbahn_api::ResourceTemplateSpec;

    /// An app template: its variables in an env Secret, which a Deployment
    /// loads, with their digest on its pod template.
    fn app() -> ResourceTemplateSpec {
        serde_json::from_value(json!({
            "crd": {"group": "templates.example.com", "kind": "App", "plural": "apps", "version": "v1"},
            "templateVersion": "1.0.0",
            "parameters": {"type": "object", "properties": {
                "env": {"type": "object", "additionalProperties": {"type": "string"}, "default": {}},
            }},
            "requires": {"*": {}},
            "manifests": [
                {"id": "envSecret", "template": {
                    "apiVersion": "v1", "kind": "Secret",
                    "metadata": {"name": "${resource.metadata.name}-app-env"},
                    "stringData": "${expand(params.env)}",
                }},
                {"id": "app", "template": {
                    "apiVersion": "apps/v1", "kind": "Deployment",
                    "metadata": {"name": "${resource.metadata.name}"},
                    "spec": {"template": {
                        "metadata": {"annotations": {"hash": "${digest(expand(params.env))}"}},
                        "spec": {"containers": [{"name": "app", "envFrom": [
                            {"secretRef": {"name": "${resource.metadata.name}-app-env"}},
                        ]}]},
                    }},
                }},
            ],
        }))
        .expect("a template")
    }

    fn instance(env: Value) -> Value {
        json!({"metadata": {"name": "shop", "namespace": "prod"}, "spec": {
            "dependencies": {
                "db": {"ref": {"kind": "Toy", "name": "orders"}},
                "upstream": {"ref": {"kind": "Web", "name": "pricing"}},
            },
            "env": env,
        }})
    }

    fn filled(password: &str) -> Value {
        json!({
            "db": {"bindingSecret": "orders-toy-binding", "outputs": {
                "host": "orders", "port": "5432", "password": password, "ca.crt": "ca",
            }},
            "upstream": {"bindingSecret": "pricing-http-binding", "outputs": {"host": "pricing", "port": "80"}},
        })
    }

    fn rendered(env: Value, deps: &Value, id: &str) -> Result<Value, Problem> {
        let spec = app();
        let renderer = Renderer::new(&spec).expect("a renderer");
        renderer
            .render_manifest_with(id, &instance(env), deps, &BTreeMap::new(), &Secrets::new())
            .map(|mut objects| objects.remove(0).object)
    }

    /// The values the env Secret holds, decoded.
    fn values(env: Value, deps: &Value) -> Value {
        use base64::Engine as _;
        let secret = rendered(env, deps, "envSecret").expect("the env Secret");
        assert!(secret.get("stringData").is_none(), "{secret}");
        let decoded: serde_json::Map<String, Value> = secret["data"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(v.as_str().unwrap_or_default())
                    .expect("base64");
                (k.clone(), json!(String::from_utf8(bytes).expect("text")))
            })
            .collect();
        Value::Object(decoded)
    }

    fn hash(env: Value, deps: &Value) -> String {
        rendered(env, deps, "app").expect("the Deployment")["spec"]["template"]["metadata"]
            ["annotations"]["hash"]
            .as_str()
            .expect("a hash")
            .to_owned()
    }

    #[test]
    fn every_variable_lands_in_the_env_secret_which_the_app_loads() {
        assert_eq!(
            values(
                json!({
                    "DB_HOST": "${{ deps.db.host }}",
                    "DB_CA": "${{ deps.db['ca.crt'] }}",
                    "LOG_LEVEL": "info",
                    "SHELL_STYLE": "${HOME}/x",
                }),
                &filled("pw"),
            ),
            json!({"DB_CA": "ca", "DB_HOST": "orders", "LOG_LEVEL": "info", "SHELL_STYLE": "${HOME}/x"})
        );
        let app = rendered(json!({}), &filled("pw"), "app").expect("the Deployment");
        assert_eq!(
            app["spec"]["template"]["spec"]["containers"][0]["envFrom"],
            json!([{"secretRef": {"name": "shop-app-env"}}])
        );
    }

    #[test]
    fn a_variable_combines_the_outputs_of_several_resources_with_cel() {
        assert_eq!(
            values(
                json!({
                    "PRICING_URL": "http://${{ deps.upstream.host }}:${{ deps.upstream.port }}/v1",
                    "BOTH": "${{ deps.db.host + '/' + deps.upstream.host }}",
                    "LITERAL": "$${{ not.an.expression }}",
                }),
                &filled("pw"),
            ),
            json!({
                "BOTH": "orders/pricing",
                "LITERAL": "${{ not.an.expression }}",
                "PRICING_URL": "http://pricing:80/v1",
            })
        );
        let failed = rendered(
            json!({"X": "${{ deps.queue.uri }}"}),
            &filled("pw"),
            "envSecret",
        )
        .expect_err("an unknown resource");
        assert!(
            failed
                .to_string()
                .contains("X: ${{ deps.queue.uri }} reads the resource \"queue\""),
            "{failed}"
        );
        let failed = rendered(
            json!({"X": "${{ deps.db.uri }}"}),
            &filled("pw"),
            "envSecret",
        )
        .expect_err("an unknown key");
        assert!(
            failed
                .to_string()
                .contains("the output \"uri\" of the resource \"db\""),
            "{failed}"
        );
    }

    #[test]
    fn a_variable_that_reads_anything_but_outputs_fails_naming_it_and_shows_no_value() {
        for (text, says) in [
            ("${{ params.env }}", "X: ${{ params.env }} reads \"params\""),
            ("${{ secret('x').y }}", "X: ${{ secret('x').y }}"),
            ("${{ deps.db.host", "no closing }}"),
        ] {
            let failed = rendered(json!({"X": text}), &filled("pw"), "envSecret").expect_err(text);
            assert!(matches!(failed, Problem::Failed { .. }), "{failed:?}");
            assert!(failed.to_string().contains(says), "{text}: {failed}");
        }
        let failed = rendered(
            json!({"X": "${{ deps.db.password + 1 }}"}),
            &filled("secret-pw"),
            "envSecret",
        )
        .expect_err("a type error");
        assert!(!failed.to_string().contains("secret-pw"), "{failed}");
        let waiting = rendered(
            json!({"X": "${{ deps.db.host }}"}),
            &json!({"db": {"bindingSecret": "orders-toy-binding"}}),
            "envSecret",
        )
        .expect_err("no outputs yet");
        assert!(matches!(waiting, Problem::Waiting { .. }), "{waiting:?}");
    }

    #[test]
    fn the_digest_changes_with_a_value_a_variable_reads_and_not_with_another_output() {
        let host = json!({"DB_HOST": "${{ deps.db.host }}"});
        let before = hash(host.clone(), &filled("pw"));
        assert_eq!(before.len(), 64);
        assert_eq!(
            hash(host, &filled("rotated")),
            before,
            "the password is not read"
        );
        let password = json!({"PW": "${{ deps.db.password }}"});
        assert_ne!(
            hash(password.clone(), &filled("pw")),
            hash(password, &filled("rotated"))
        );
        assert_ne!(
            hash(json!({"A": "1"}), &filled("pw")),
            hash(json!({"A": "2"}), &filled("pw"))
        );
    }

    #[test]
    fn expanded_values_land_only_in_a_secret_and_their_digest_anywhere() {
        check(&app()).expect("expand() in a Secret, its digest in an annotation");
        let mut leaked = app();
        leaked.manifests[1].template["metadata"]["annotations"] =
            json!({"x": "${expand(params.env)['A']}"});
        let refused = check(&leaked).expect_err("expand() in an annotation");
        assert_eq!(refused.reason, reason::SECRET_OUTSIDE_SECRET);
        assert!(refused.message.contains("expand()"), "{refused}");
    }

    fn given() -> BTreeMap<String, Option<BTreeMap<String, String>>> {
        BTreeMap::from([
            (
                "db".to_owned(),
                Some(BTreeMap::from([
                    ("host".to_owned(), "orders".to_owned()),
                    ("port".to_owned(), "5432".to_owned()),
                    ("ca.crt".to_owned(), "ca".to_owned()),
                ])),
            ),
            ("cache".to_owned(), None),
        ])
    }

    #[test]
    fn text_outside_double_braces_is_kept_and_the_escape_writes_them() {
        let g = given();
        assert_eq!(
            expand(&g, "plain ${HOME} $(X)"),
            Ok("plain ${HOME} $(X)".to_owned())
        );
        assert_eq!(
            expand(&g, "a $${{ b }} ${{ deps.db.host }}"),
            Ok("a ${{ b }} orders".to_owned())
        );
        assert_eq!(
            expand(
                &g,
                "${{deps.db['ca.crt']}}:${{ string(int(deps.db.port) + 1) }}"
            ),
            Ok("ca:5433".to_owned())
        );
        assert_eq!(
            expand(&g, "${{ {'a': deps.db.host}['a'] }}"),
            Ok("orders".to_owned()),
            "braces inside the expression"
        );
    }

    #[test]
    fn what_is_not_there_fails_naming_it_and_a_resource_without_outputs_waits() {
        let g = given();
        for (text, says) in [
            (
                "${{ deps.queue.uri }}",
                "the resource \"queue\", which spec.dependencies",
            ),
            (
                "${{ deps.db.uri }}",
                "the output \"uri\" of the resource \"db\"",
            ),
            ("${{ params.size }}", "reads \"params\""),
            (
                "${{ deps.db.host",
                "no closing }}; for a literal ${{, write $${{",
            ),
            ("${{ }}", "holds no expression"),
        ] {
            match expand(&g, text) {
                Err(Fault::Failed(m)) => assert!(m.contains(says), "{text}: {m}"),
                other => panic!("{text}: {other:?}"),
            }
        }
        assert_eq!(
            expand(&g, "${{ deps.cache.host }}"),
            Err(Fault::Waiting("cache".to_owned()))
        );
    }

    #[test]
    fn a_digest_is_one_call_and_shows_nothing() {
        assert!(is_digest("digest(expand(params.env))"));
        assert!(is_digest(" digest( {'a': ')'} ) "));
        assert!(!is_digest("digest(params.a) + params.b"));
        assert!(!is_digest("digests(params.a)"));
        assert_eq!(
            digest(&json!({"b": 1, "a": 2})),
            digest(&json!({"a": 2, "b": 1}))
        );
        assert_eq!(digest(&json!("x")).len(), 64);
    }
}
