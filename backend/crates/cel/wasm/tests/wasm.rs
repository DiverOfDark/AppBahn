//! The engine built for `wasm32-unknown-unknown` evaluates the corpus under
//! wasmtime to the values it gives natively.
//!
//! `APPBAHN_CEL_WASM` names a built module; without it, the test builds one
//! with the cargo that runs it, in a target directory of its own.

#[path = "../../tests/it/support/corpus.rs"]
#[allow(dead_code)]
mod corpus;

use std::path::PathBuf;
use std::process::Command;

use appbahn_cel_wasm::evaluate;
use corpus::{Corpus, Expect};
use serde_json::{Value as Json, json};
use wasmtime::{Engine, Instance, Module, Store, TypedFunc};

/// The module: the one `APPBAHN_CEL_WASM` names, or one built now.
fn module() -> PathBuf {
    if let Some(path) = std::env::var_os("APPBAHN_CEL_WASM") {
        return path.into();
    }
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("wasm");
    let status = Command::new(env!("CARGO"))
        .args(["build", "--release", "-p", "appbahn-cel-wasm"])
        .args(["--target", "wasm32-unknown-unknown", "--target-dir"])
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the module builds");
    target.join("wasm32-unknown-unknown/release/appbahn_cel_wasm.wasm")
}

/// The module, instantiated with its exports.
struct Guest {
    store: Store<()>,
    instance: Instance,
    alloc: TypedFunc<u32, u32>,
    run: TypedFunc<(u32, u32), u32>,
    free: TypedFunc<(u32, u32), ()>,
}

impl Guest {
    fn new(path: &PathBuf) -> Guest {
        let engine = Engine::default();
        let module = Module::from_file(&engine, path).expect("the module loads");
        // The module runs in any host: it imports nothing, not even
        // wasm-bindgen's glue.
        let imports: Vec<_> = module
            .imports()
            .map(|i| format!("{}.{}", i.module(), i.name()))
            .collect();
        assert!(imports.is_empty(), "the module needs a host: {imports:?}");
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[]).expect("the module instantiates");
        let alloc = instance.get_typed_func(&mut store, "alloc").expect("alloc");
        let run = instance.get_typed_func(&mut store, "run").expect("run");
        let free = instance.get_typed_func(&mut store, "free").expect("free");
        Guest {
            store,
            instance,
            alloc,
            run,
            free,
        }
    }

    /// Sends a request and reads the response, freeing both buffers.
    fn call(&mut self, request: &Json) -> Json {
        let memory = self
            .instance
            .get_memory(&mut self.store, "memory")
            .expect("a memory");
        let input = serde_json::to_vec(request).expect("JSON");
        let len = u32::try_from(input.len()).expect("a small request");
        let ptr = self.alloc.call(&mut self.store, len).expect("alloc runs");
        memory
            .write(&mut self.store, ptr as usize, &input)
            .expect("the request fits");
        let out = self
            .run
            .call(&mut self.store, (ptr, len))
            .expect("run runs");
        let mut size = [0u8; 4];
        memory
            .read(&self.store, out as usize, &mut size)
            .expect("the response's length");
        let size = u32::from_le_bytes(size);
        let mut text = vec![0u8; size as usize];
        memory
            .read(&self.store, out as usize + 4, &mut text)
            .expect("the response");
        self.free
            .call(&mut self.store, (ptr, len))
            .expect("free runs");
        self.free
            .call(&mut self.store, (out, size + 4))
            .expect("free runs");
        serde_json::from_slice(&text).expect("JSON from the module")
    }
}

/// One request per corpus environment, with every expression that
/// evaluates in it.
fn requests(corpus: &Corpus) -> Vec<Json> {
    corpus
        .environments
        .iter()
        .map(|(name, environment)| {
            let variables: serde_json::Map<_, _> = environment
                .vars
                .iter()
                .map(|(n, v)| {
                    (
                        n.clone(),
                        json!({ "schema": v.schema, "resource": v.resource }),
                    )
                })
                .collect();
            let bindings: serde_json::Map<_, _> = environment
                .vars
                .iter()
                .map(|(n, v)| (n.clone(), v.json.clone()))
                .collect();
            let expressions: Vec<_> = corpus
                .values()
                .filter(|(c, _)| c.env == *name)
                .map(|(c, _)| c.expr.clone())
                .collect();
            json!({ "variables": variables, "bindings": bindings, "expressions": expressions })
        })
        .collect()
}

#[test]
fn the_webassembly_build_gives_the_native_values() {
    let corpus = Corpus::load();
    let mut guest = Guest::new(&module());
    let mut evaluated = 0;
    for request in requests(&corpus) {
        let native = evaluate(&request);
        let results = native["results"]
            .as_array()
            .unwrap_or_else(|| panic!("native results: {native}"));
        evaluated += results.iter().filter(|r| r.get("value").is_some()).count();
        assert_eq!(guest.call(&request), native);
    }
    let expected = corpus
        .cases
        .iter()
        .filter(|c| matches!(c.expect, Expect::Value { .. }))
        .count();
    assert!(expected >= 100, "the corpus has {expected} values");
    assert_eq!(evaluated, expected, "every corpus value evaluates");
    // Expressions as deep as the engine takes, and deeper, fit the module's
    // stack: they give the native results, not a trap.
    let deep: Vec<String> = (1..=128)
        .flat_map(|n| {
            [
                format!("{}x{}", "x + (".repeat(n), ")".repeat(n)),
                format!("{}x{}", "[".repeat(n), "]".repeat(n)),
                format!("{}x{}", "[1].map(y, ".repeat(n), ")".repeat(n)),
                format!("{}x{}", "cel.bind(y, x, ".repeat(n), ")".repeat(n)),
                format!("{}x", "-".repeat(n)),
            ]
        })
        .collect();
    let request = json!({
        "variables": {"x": {"schema": {"type": "integer"}}},
        "bindings": {"x": 1},
        "expressions": deep,
    });
    assert_eq!(guest.call(&request), evaluate(&request));
    // A request the module cannot read gets an error, not a trap.
    assert!(guest.call(&json!({}))["error"].is_string());
    assert!(guest.call(&json!({"expressions": ["1 +"]}))["results"][0]["error"].is_string());
}
