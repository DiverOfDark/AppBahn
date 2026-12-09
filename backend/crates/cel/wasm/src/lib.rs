//! AppBahn's CEL engine as a WebAssembly module for `wasm32-unknown-unknown`,
//! the target the web console runs. The module imports nothing, so any host
//! can run it: a browser, Node, wasmtime.
//!
//! A host passes one request as JSON and gets one response back:
//!
//! 1. `alloc(len)` returns a buffer of `len` bytes; the host writes the
//!    request there.
//! 2. `run(ptr, len)` evaluates the request and returns a pointer to the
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

use appbahn_cel::{Bindings, Env, Type, Value};
use serde_json::{Value as Json, json};

/// Evaluates a request; see the crate's documentation for its form.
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

    /// Evaluates the request at `ptr` and returns the response.
    ///
    /// # Safety
    ///
    /// `ptr` and `len` are a buffer `alloc` returned, with the request in it.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn run(ptr: *const u8, len: u32) -> *const u8 {
        // SAFETY: the caller wrote `len` bytes at a pointer `alloc` returned.
        let input = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
        let response = match serde_json::from_slice(input) {
            Ok(request) => super::evaluate(&request),
            Err(e) => serde_json::json!({ "error": e.to_string() }),
        };
        let text = response.to_string().into_bytes();
        let mut out = (text.len() as u32).to_le_bytes().to_vec();
        out.extend(text);
        Box::into_raw(out.into_boxed_slice()).cast()
    }
}
