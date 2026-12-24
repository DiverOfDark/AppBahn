//! AppBahn's CEL engine as a WebAssembly module for `wasm32-unknown-unknown`,
//! the target the web console runs. It carries no time zone database, which
//! would add a quarter to its size: it imports one function, which any host
//! can give (a browser from `Intl`, wasmtime from its own database):
//!
//! - `env.zone_offset(name, len, seconds) -> offset`: the offset, in seconds
//!   east of UTC, of the zone named by the `len` bytes of UTF-8 at `name`, at
//!   the instant `seconds` (Unix seconds, an i64), or `i32::MIN` when there
//!   is no such zone.
//!
//! A host passes one request as JSON and gets one response back:
//!
//! 1. `alloc(len)` returns a buffer of `len` bytes; the host writes the
//!    request there.
//! 2. `run(ptr, len)` answers the request and returns a pointer to the
//!    response: its length (4 bytes, little-endian), then the JSON.
//! 3. `free(ptr, len)` releases a buffer: the request's, and the response's
//!    with `len` its length plus 4.
//!
//! The request:
//!
//! ```json
//! {
//!   "variables": {"params": {"schema": {"type": "object"}, "resource": false}},
//!   "bindings": {"params": {"instances": 3}},
//!   "expressions": ["params.instances > 1"]
//! }
//! ```
//!
//! Each variable is typed by its OpenAPI v3 schema, as a resource's root
//! when `resource` is true. The response has one result per expression, in
//! order: `{"type": "bool", "value": "true"}`, the value as a CEL literal,
//! or `{"error": "..."}`. A request that cannot be read gets
//! `{"error": "..."}` alone.
//!
//! A request with a `text` asks about text with `${{ }}` expressions
//! (`appbahn_cel::expansion`) instead:
//!
//! ```json
//! {
//!   "text": "http://${{ deps.db.h }}",
//!   "resources": {"db": ["host", "port"], "queue": null},
//!   "cursor": 20
//! }
//! ```
//!
//! `resources` has the output keys of each resource the instance uses, null
//! where they are not known. The response has the `marks` to colour the text
//! by, its `faults` and, with a `cursor`, the `suggestions` for that place.
//! With `at`, a place, it has the `meaning` of the name there, or null. With
//! `visible`, the outputs as `{"db": {"host": "x", "password": null},
//! "queue": null}`, null for a value kept from the person, it has the
//! `preview` of the text's value, whose parts are text, hidden or unknown.
//! Every position, `cursor` too, counts UTF-16 units, as JavaScript does.

use std::ops::Range;

use appbahn_cel::expansion::{self, FaultKind, Resources, Shown, Visible};
use appbahn_cel::{Bindings, Env, MarkKind, SuggestionKind, Type, Value};
use serde_json::{Value as Json, json};

/// Answers a request; see the crate's documentation for its forms.
pub fn answer(request: &Json) -> Json {
    match request.get("text") {
        None => evaluate(request),
        Some(text) => describe(text, request).unwrap_or_else(|e| json!({ "error": e })),
    }
}

/// The bytes before each UTF-16 unit of a text, and those before its end.
struct Units(Vec<usize>);

impl Units {
    fn new(text: &str) -> Units {
        let units = text
            .char_indices()
            .flat_map(|(at, c)| std::iter::repeat_n(at, c.len_utf16()));
        Units(units.chain([text.len()]).collect())
    }

    /// The unit at the byte `at`.
    fn unit(&self, at: usize) -> usize {
        self.0.partition_point(|&byte| byte < at)
    }

    fn span(&self, span: &Range<usize>) -> [usize; 2] {
        [self.unit(span.start), self.unit(span.end)]
    }
}

fn describe(text: &Json, request: &Json) -> Result<Json, String> {
    let text = text.as_str().ok_or("text is not a string")?;
    let resources: Resources = match request.get("resources") {
        None => Resources::new(),
        Some(r) => serde_json::from_value(r.clone()).map_err(|e| format!("resources: {e}"))?,
    };
    let units = Units::new(text);
    let marks: Vec<_> = appbahn_cel::marks(text)
        .iter()
        .map(|m| {
            let kind = match m.kind {
                MarkKind::Bracket => "bracket",
                MarkKind::Name => "name",
                MarkKind::Function => "function",
                MarkKind::Text => "text",
                MarkKind::Constant => "constant",
            };
            json!({ "kind": kind, "span": units.span(&m.span) })
        })
        .collect();
    let faults: Vec<_> = expansion::faults(text, &resources)
        .iter()
        .map(|f| {
            let mut fault = match &f.kind {
                FaultKind::Unclosed => json!({ "kind": "unclosed" }),
                FaultKind::Empty => json!({ "kind": "empty" }),
                FaultKind::Name(name) => json!({ "kind": "name", "name": name }),
                FaultKind::Resource(name) => json!({ "kind": "resource", "resource": name }),
                FaultKind::Unknown(name) => json!({ "kind": "unknown", "resource": name }),
                FaultKind::Output { resource, key } => {
                    json!({ "kind": "output", "resource": resource, "key": key })
                }
                FaultKind::Invalid(message) => json!({ "kind": "invalid", "message": message }),
                FaultKind::NotText => json!({ "kind": "notText" }),
                FaultKind::Failed => json!({ "kind": "failed" }),
            };
            fault["span"] = json!(units.span(&f.span));
            fault
        })
        .collect();
    let mut response = json!({ "marks": marks, "faults": faults });
    let place = |name: &str| {
        request
            .get(name)
            .map(|at| {
                at.as_u64()
                    .and_then(|at| usize::try_from(at).ok())
                    .and_then(|at| units.0.get(at).copied())
                    .ok_or_else(|| format!("{name} is not a place in the text"))
            })
            .transpose()
    };
    if let Some(at) = place("cursor")? {
        response["suggestions"] = suggestions(text, at, &resources, &units);
    }
    if let Some(at) = place("at")? {
        response["meaning"] = appbahn_cel::meaning(text, at).map_or(Json::Null, |m| {
            let mut json = json!({ "span": units.span(&m.span) });
            describe_kind(&mut json, &m.kind, &m.signature, m.help);
            json
        });
    }
    if let Some(visible) = request.get("visible") {
        let visible =
            serde_json::from_value(visible.clone()).map_err(|e| format!("visible: {e}"))?;
        response["preview"] = preview(text, &visible);
    }
    Ok(response)
}

/// Says in `json` what a suggestion or a name is.
fn describe_kind(json: &mut Json, kind: &SuggestionKind, signature: &str, help: &str) {
    match kind {
        SuggestionKind::Root => json["kind"] = json!("root"),
        SuggestionKind::Resource(name) => {
            json["kind"] = json!("resource");
            json["resource"] = json!(name);
        }
        SuggestionKind::Output { resource, key } => {
            json["kind"] = json!("output");
            json["resource"] = json!(resource);
            json["key"] = json!(key);
        }
        SuggestionKind::Function => {
            json["kind"] = json!("function");
            json["signature"] = json!(signature);
            json["help"] = json!(help);
        }
    }
}

/// The value of `text` as far as `visible` tells it, part by part.
fn preview(text: &str, visible: &Visible) -> Json {
    expansion::preview(text, visible)
        .into_iter()
        .map(|part| match part {
            Shown::Text(text) => json!({ "kind": "text", "text": text }),
            Shown::Hidden => json!({ "kind": "hidden" }),
            Shown::Unknown => json!({ "kind": "unknown" }),
        })
        .collect()
}

fn suggestions(text: &str, at: usize, resources: &Resources, units: &Units) -> Json {
    let found = appbahn_cel::suggest(text, at, resources);
    let options: Vec<_> = found
        .options
        .iter()
        .map(|o| {
            let mut option = json!({
                "label": o.label,
                "insert": o.insert,
                "span": units.span(&o.span),
                "cursor": o.insert[..o.cursor].encode_utf16().count(),
            });
            describe_kind(&mut option, &o.kind, &o.signature, o.help);
            option
        })
        .collect();
    json!({
        "typed": units.span(&found.typed),
        "eager": found.eager,
        "options": options,
    })
}

/// Evaluates a request's expressions.
pub fn evaluate(request: &Json) -> Json {
    match results(request) {
        Ok(results) => json!({ "results": results }),
        Err(e) => json!({ "error": e }),
    }
}

fn results(request: &Json) -> Result<Vec<Json>, String> {
    let empty = serde_json::Map::new();
    let variables = match request.get("variables") {
        None => &empty,
        Some(v) => v.as_object().ok_or("variables is not an object")?,
    };
    let bindings_json = match request.get("bindings") {
        None => &empty,
        Some(b) => b.as_object().ok_or("bindings is not an object")?,
    };
    let expressions = request
        .get("expressions")
        .and_then(Json::as_array)
        .ok_or("expressions is not a list")?;

    let mut types = Vec::new();
    let mut bindings = Bindings::new();
    for (name, var) in variables {
        let schema = var
            .get("schema")
            .ok_or_else(|| format!("the variable {name} has no schema"))?;
        let ty = if var.get("resource").and_then(Json::as_bool) == Some(true) {
            Type::from_resource_schema(name, schema)
        } else {
            Type::from_schema(name, schema)
        };
        if let Some(value) = bindings_json.get(name) {
            let value = Value::from_json(&ty, value).map_err(|e| format!("{name}: {e}"))?;
            bindings.insert(name.clone(), value);
        }
        types.push((name.clone(), ty));
    }
    let env = Env::new(types).map_err(|e| e.to_string())?;
    expressions
        .iter()
        .map(|expr| {
            let expr = expr.as_str().ok_or("an expression is not a string")?;
            Ok(match env.compile(expr) {
                Err(e) => json!({ "error": e.to_string() }),
                Ok(program) => match program.eval(&bindings) {
                    Ok(v) => json!({
                        "type": program.result_type().to_string(),
                        "value": v.to_string(),
                    }),
                    Err(e) => json!({ "error": e.to_string() }),
                },
            })
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
mod exports {
    /// What a host returns for a name that is not a zone.
    const NO_ZONE: i32 = i32::MIN;

    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        fn zone_offset(name: *const u8, len: u32, seconds: i64) -> i32;
    }

    /// A named zone's offset at an instant, from the host.
    fn host_zone_offset(name: &str, seconds: i64) -> Option<i32> {
        let len = u32::try_from(name.len()).ok()?;
        // SAFETY: the host only reads the `len` bytes at `name`, a live
        // string.
        let offset = unsafe { zone_offset(name.as_ptr(), len, seconds) };
        (offset != NO_ZONE).then_some(offset)
    }

    /// A buffer of `len` bytes for the host to write a request into.
    #[unsafe(no_mangle)]
    pub extern "C" fn alloc(len: u32) -> *mut u8 {
        Box::into_raw(vec![0u8; len as usize].into_boxed_slice()).cast()
    }

    /// Releases a buffer `alloc` or `run` returned, with its length.
    ///
    /// # Safety
    ///
    /// `ptr` and `len` are a buffer this module returned and has not freed.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn free(ptr: *mut u8, len: u32) {
        // SAFETY: the caller passes a buffer from `alloc` or `run`, which
        // both come from a boxed slice of exactly `len` bytes.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len as usize)) });
    }

    /// Answers the request at `ptr` and returns the response.
    ///
    /// # Safety
    ///
    /// `ptr` and `len` are a buffer `alloc` returned, with the request in it.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn run(ptr: *const u8, len: u32) -> *const u8 {
        appbahn_cel::set_zone_offsets(host_zone_offset);
        // SAFETY: the caller wrote `len` bytes at a pointer `alloc` returned.
        let input = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
        let response = match serde_json::from_slice(input) {
            Ok(request) => super::answer(&request),
            Err(e) => serde_json::json!({ "error": e.to_string() }),
        };
        let text = response.to_string().into_bytes();
        let mut out = (text.len() as u32).to_le_bytes().to_vec();
        out.extend(text);
        Box::into_raw(out.into_boxed_slice()).cast()
    }
}
