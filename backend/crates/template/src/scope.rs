//! What a template's expressions may read: the variables in scope, and what
//! `forEach`, `includeWhen` and `randomString()` add to a manifest.

use std::collections::{BTreeMap, BTreeSet};

use appbahn_api::{Manifest, ResourceTemplateSpec};
use appbahn_cel::{Env, Program, Type};
use serde_json::{Value, json};

use crate::expr::{expressions, is_call, one_expression, program, roots};
use crate::path::{FieldPath, Step, at, show, strings};
use crate::refs::{self, REFS};
use crate::rejection::{Rejection, reason};
use crate::secrets::{self, SECRET_FUNCTION};
use crate::slots::{self, DEPS};

/// The function that draws random letters and digits: `randomString(n)`.
pub const RANDOM_FUNCTION: &str = "randomString";

/// Why a random value may fill only a manifest's field.
pub(crate) const KEPT: &str = "it fills a field of a manifest's object, whose value is drawn when the object is created and kept on every later render";

/// The field whose expression gives outputs the template cannot list.
pub(crate) const OUTPUTS_FROM: &str = "outputsFrom";

/// The list slot a manifest's `forEach` renders the entries of, if it does:
/// `topics` for `forEach: ${deps.topics}`.
pub(crate) fn slot_of(manifest: &Manifest) -> Option<String> {
    let list = manifest.for_each.as_deref()?;
    let exprs = expressions(list).ok()?;
    let [expr] = exprs.as_slice() else {
        return None;
    };
    expr.trim()
        .strip_prefix(DEPS)?
        .strip_prefix('.')
        .map(str::to_owned)
}

/// The fields of a manifest's object that a random value fills, as the
/// template writes them: each is drawn once and kept, so it must be a
/// field of maps from the object's root, never inside a list, whose items
/// cannot be kept, and in a Secret a key of `stringData`, not all of it. A
/// rejection's path is from the manifest.
pub(crate) fn random_fields(manifest: &Manifest) -> Result<Vec<FieldPath>, Rejection> {
    let id = &manifest.id;
    let mut out = Vec::new();
    for (path, text) in strings(&manifest.template) {
        let exprs = expressions(&text).unwrap_or_default();
        if !exprs.iter().any(|e| is_call(e, RANDOM_FUNCTION)) {
            continue;
        }
        let mut at = at!["template"];
        at.extend(path.iter().cloned());
        let refuse = |m: String| {
            Rejection::new(
                reason::INVALID_EXPRESSION,
                format!(
                    "manifest {id:?} at {} calls {RANDOM_FUNCTION}(): {KEPT}; {m}",
                    show(&path)
                ),
            )
            .at(at.clone())
        };
        let keys: Option<Vec<&str>> = path
            .iter()
            .map(|s| match s {
                Step::Key(k) => Some(k.as_str()),
                Step::Index(_) => None,
            })
            .collect();
        let Some(keys) = keys else {
            return Err(refuse(
                "an item of a list cannot be kept, so give the value a field outside lists"
                    .to_owned(),
            ));
        };
        if secrets::is_secret(manifest) && keys == ["stringData"] {
            return Err(refuse(
                "give each key of stringData its own field, such as stringData.password".to_owned(),
            ));
        }
        out.push(FieldPath::of(&keys));
    }
    Ok(out)
}

/// The types of the variables expressions see: the instance's parameters
/// as `params`, the instance itself as `resource`, what fills its slots as
/// `deps`, the resources its reference parameters name as `refs`, and each
/// manifest by its id: its object, or for a manifest with
/// `forEach` a map from each key to its object.
pub(crate) struct Variables {
    pub params: Type,
    pub resource: Type,
    pub deps: Type,
    /// Every variable of `env`.
    vars: Vec<(String, Type)>,
    pub env: Env,
    /// What `forEach`, `key` and `includeWhen` see: `params`, `resource`
    /// without its status, `deps`, which only a `forEach` over a list slot
    /// reads, and `refs`, which neither reads.
    spec_only: Vec<(String, Type)>,
    /// The manifest ids.
    ids: BTreeSet<String>,
    /// The list slots.
    lists: BTreeSet<String>,
}

/// The variables expressions see, for these checked parameters and the
/// template's slots and manifests.
pub(crate) fn environment(
    parameters: &Value,
    template: &ResourceTemplateSpec,
) -> Result<Variables, Rejection> {
    let (requires, manifests) = (&template.requires, &template.manifests);
    let spec = crate::spec_schema(parameters, template);
    let resource = json!({
        "type": "object",
        "properties": {
            "spec": spec,
            "status": appbahn_api::generated_status_schema(),
        },
    });
    let own = json!({"type": "object", "properties": {"spec": spec}});
    let params = Type::from_schema("params", parameters);
    let resource = Type::from_resource_schema("resource", &resource);
    let deps = slots::deps_type(requires);
    let references = refs::refs_type();
    let spec_only = vec![
        ("params".to_owned(), params.clone()),
        (
            "resource".to_owned(),
            Type::from_resource_schema("resource", &own),
        ),
        (DEPS.to_owned(), deps.clone()),
        (REFS.to_owned(), references.clone()),
    ];
    let mut vars = vec![
        ("params".to_owned(), params.clone()),
        ("resource".to_owned(), resource.clone()),
        (DEPS.to_owned(), deps.clone()),
        (REFS.to_owned(), references),
    ];
    vars.extend(manifests.iter().map(|m| {
        let ty = if m.for_each.is_some() {
            Type::Map(Box::new(Type::String), Box::new(Type::Dyn))
        } else {
            Type::Dyn
        };
        (m.id.clone(), ty)
    }));
    let schema = |e: appbahn_cel::EnvError| {
        Rejection::new(reason::INVALID_SCHEMA, e.to_string()).at(at!["parameters"])
    };
    let env = Env::new(vars.clone())
        .and_then(|e| e.with_lookup(SECRET_FUNCTION))
        .and_then(|e| e.with_random(RANDOM_FUNCTION))
        .and_then(crate::mapping::with_functions)
        .map_err(schema)?;
    Ok(Variables {
        params,
        resource,
        deps,
        vars,
        env,
        spec_only,
        ids: manifests.iter().map(|m| m.id.clone()).collect(),
        lists: requires
            .iter()
            .filter(|(_, s)| s.multiple)
            .map(|(name, _)| name.clone())
            .collect(),
    })
}

/// A manifest's `forEach`, compiled: the list, the key, and the variables
/// its object's expressions see, `each` among them.
pub(crate) struct ForEach {
    /// The list's expression, without its `${…}`.
    pub list: String,
    pub list_program: Program,
    /// The list the expression starts from: when it is absent, the
    /// manifest has no items, but any other failure is an error.
    pub source: Source,
    /// The key, as written: text with expressions.
    pub key: String,
    /// Each expression of the key's program, by its text.
    pub key_programs: BTreeMap<String, Program>,
    /// The variables of the manifest's object: every other variable, and
    /// `each`.
    pub env: Env,
}

/// The list a `forEach` expression starts from.
pub(crate) enum Source {
    /// The expression is a field path, such as `params.topics`.
    Itself,
    /// The field path the expression transforms, such as `params.topics`
    /// in `params.topics.filter(t, t.enabled)`.
    Path(Program),
    /// The expression starts from no field path.
    Unknown,
}

/// The field path at the start of a `forEach` expression, and whether it is
/// the whole expression: `params.topics` in `params.topics.map(t, t.name)`.
fn source_path(expr: &str) -> Option<(&str, bool)> {
    let expr = expr.trim();
    let end = expr
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .unwrap_or(expr.len());
    let mut path = &expr[..end];
    if end < expr.len() && expr[end..].trim_start().starts_with('(') {
        // The last name is a function's, not a field's.
        path = path.rsplit_once('.').map_or("", |(p, _)| p);
    }
    let valid = !path.is_empty()
        && path.contains('.')
        && path.split('.').all(|part| {
            part.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        });
    valid.then_some((path, path.len() == expr.len()))
}

/// Checks and compiles a manifest's `forEach` and `key`: `None` for a
/// manifest without them. A rejection's path is from the manifest.
pub(crate) fn for_each(
    vars: &Variables,
    manifest: &Manifest,
) -> Result<Option<ForEach>, Rejection> {
    let id = &manifest.id;
    let invalid = |field: &str, m: String| {
        Rejection::new(reason::INVALID_FOR_EACH, format!("manifest {id:?} {m}")).at(at![field])
    };
    let (list, key) = match (&manifest.for_each, &manifest.key) {
        (None, None) => return Ok(None),
        (Some(list), Some(key)) => (list, key),
        (Some(_), None) => {
            return Err(invalid(
                "forEach",
                "has forEach but no key; give each item's object a stable identity, such as key: ${each.name}".to_owned(),
            ));
        }
        (None, Some(_)) => return Err(invalid("key", "has a key but no forEach".to_owned())),
    };
    let expr = one_expression(list, "forEach").map_err(|m| invalid("forEach", m))?;
    let own_spec = |place: &str, expr: &str| -> Result<(), Rejection> {
        if is_call(expr, SECRET_FUNCTION) {
            return Err(invalid(
                place,
                format!("{place} reads secret(): items come from the instance's own spec"),
            ));
        }
        if is_call(expr, RANDOM_FUNCTION) {
            return Err(invalid(
                place,
                format!(
                    "{place} calls {RANDOM_FUNCTION}(): {KEPT}; {place} must give the same value on every render"
                ),
            ));
        }
        if let Some(other) = roots(expr).into_iter().find(|r| vars.ids.contains(r)) {
            return Err(invalid(
                place,
                format!(
                    "{place} reads {other:?}: items come from the instance's own spec, never from another object, so every object to render is known when the instance is applied"
                ),
            ));
        }
        let over_slot = place == "forEach"
            && expr
                .trim()
                .strip_prefix("deps.")
                .is_some_and(|slot| vars.lists.contains(slot));
        if roots(expr).contains(DEPS) && !over_slot {
            return Err(invalid(
                place,
                format!(
                    "{place} reads deps: a forEach over a slot is ${{deps.<slot>}} of a list slot, whose entries the instance names, and a key reads only each"
                ),
            ));
        }
        if roots(expr).contains(REFS) {
            return Err(invalid(
                place,
                format!(
                    "{place} reads refs: items come from the instance's own spec, such as the list parameter that holds the references, and a key reads only each"
                ),
            ));
        }
        Ok(())
    };
    own_spec("forEach", expr)?;
    let spec_only = Env::new(vars.spec_only.clone())
        .map_err(|e| Rejection::new(reason::INVALID_SCHEMA, e.to_string()).at(at!["forEach"]))?;
    let list_program = program(&spec_only, &format!("manifest {id:?} forEach"), expr)
        .map_err(|r| Rejection::new(reason::INVALID_FOR_EACH, r.message).at(at!["forEach"]))?;
    let source = match source_path(expr) {
        Some((_, true)) => Source::Itself,
        Some((path, false)) => spec_only
            .compile(path)
            .map_or(Source::Unknown, Source::Path),
        None => Source::Unknown,
    };
    let each = match list_program.result_type() {
        Type::List(item) => (**item).clone(),
        // The entries of a list slot, by name.
        Type::Map(_, entry) if slot_of(manifest).is_some() => (**entry).clone(),
        Type::Dyn => Type::Dyn,
        other => {
            return Err(invalid(
                "forEach",
                format!("forEach gives {other}, not a list"),
            ));
        }
    };
    let with_each = |base: &[(String, Type)]| {
        let mut all = base.to_vec();
        all.push(("each".to_owned(), each.clone()));
        Env::new(all)
            .and_then(|e| e.with_lookup(SECRET_FUNCTION))
            .and_then(|e| e.with_random(RANDOM_FUNCTION))
            .and_then(crate::mapping::with_functions)
            .map_err(|e| invalid("forEach", format!("forEach: {e}")))
    };
    let key_env = with_each(&vars.spec_only)?;
    let key_exprs = expressions(key).map_err(|m| invalid("key", format!("key: {m}")))?;
    if key_exprs.is_empty() {
        return Err(invalid(
            "key",
            "key has no expression; it must read each, such as ${each.name}".to_owned(),
        ));
    }
    if !key_exprs.iter().any(|e| roots(e).contains("each")) {
        return Err(invalid(
            "key",
            "key does not read each, so items cannot have keys of their own".to_owned(),
        ));
    }
    let mut key_programs = BTreeMap::new();
    for e in &key_exprs {
        own_spec("key", e)?;
        let p = program(&key_env, &format!("manifest {id:?} key"), e)
            .map_err(|r| Rejection::new(reason::INVALID_FOR_EACH, r.message).at(at!["key"]))?;
        if key.trim().len() == e.len() + 3 && !matches!(p.result_type(), Type::String | Type::Dyn) {
            return Err(invalid(
                "key",
                format!("key is of type {}, not string", p.result_type()),
            ));
        }
        key_programs.insert((*e).to_owned(), p);
    }
    Ok(Some(ForEach {
        list: (*expr).to_owned(),
        list_program,
        source,
        key: key.clone(),
        key_programs,
        env: with_each(&vars.vars)?,
    }))
}

/// Checks and compiles a manifest's `includeWhen`: `None` for a manifest
/// without one. It is one expression of type `bool` over what `forEach`
/// sees, the instance's own spec and its slots, so whether an object is
/// rendered is known before anything is applied. A rejection's path is
/// from the manifest.
pub(crate) fn include_when(
    vars: &Variables,
    manifest: &Manifest,
) -> Result<Option<Program>, Rejection> {
    let Some(text) = &manifest.include_when else {
        return Ok(None);
    };
    let id = &manifest.id;
    let invalid = |m: String| {
        Rejection::new(reason::INVALID_INCLUDE_WHEN, format!("manifest {id:?} {m}"))
            .at(at!["includeWhen"])
    };
    let expr = one_expression(text, "includeWhen").map_err(invalid)?;
    if is_call(expr, SECRET_FUNCTION) {
        return Err(invalid(
            "includeWhen reads secret(); it reads only the instance's own spec and its slots"
                .to_owned(),
        ));
    }
    if is_call(expr, RANDOM_FUNCTION) {
        return Err(invalid(format!(
            "includeWhen calls {RANDOM_FUNCTION}(): {KEPT}; includeWhen must give the same value on every render"
        )));
    }
    if let Some(other) = roots(expr).into_iter().find(|r| vars.ids.contains(r)) {
        return Err(invalid(format!(
            "includeWhen reads {other:?}: whether a manifest renders comes from the instance's own spec and its slots, never from another object"
        )));
    }
    let env = Env::new(vars.spec_only.clone()).map_err(|e| {
        Rejection::new(reason::INVALID_SCHEMA, e.to_string()).at(at!["includeWhen"])
    })?;
    let compiled = program(&env, &format!("manifest {id:?} includeWhen"), expr)
        .map_err(|r| r.at(at!["includeWhen"]))?;
    if !matches!(compiled.result_type(), Type::Bool | Type::Dyn) {
        return Err(invalid(format!(
            "includeWhen is of type {}, not bool",
            compiled.result_type()
        )));
    }
    Ok(Some(compiled))
}
