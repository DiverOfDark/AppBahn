//! The engine built for `wasm32-unknown-unknown` evaluates the corpus under
//! wasmtime to the values it gives natively. The module's one import, a
//! named zone's offset, is answered from `jiff`'s database, the one the
//! native engine reads.
//!
//! `APPBAHN_CEL_WASM` names a built module; without it, the test builds one
//! with the cargo that runs it, in a target directory of its own.

#[path = "../../tests/it/support/corpus.rs"]
#[allow(dead_code)]
mod corpus;

use std::path::PathBuf;
use std::process::Command;

use appbahn_cel_wasm::{answer, evaluate};
use corpus::{Corpus, Expect};
use serde_json::{Value as Json, json};
use wasmtime::{Caller, Engine, Instance, Linker, Module, Store, TypedFunc};

/// The module: the one `APPBAHN_CEL_WASM` names, or one built now.
fn module() -> PathBuf {
    if let Some(path) = std::env::var_os("APPBAHN_CEL_WASM") {
        return path.into();
    }
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("wasm");
    let status = Command::new(env!("CARGO"))
        .args(["build", "--profile", "wasm", "-p", "appbahn-cel-wasm"])
        .args(["--target", "wasm32-unknown-unknown", "--target-dir"])
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the module builds");
    target.join("wasm32-unknown-unknown/wasm/appbahn_cel_wasm.wasm")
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
        // The module asks its host for time zones and nothing else, not
        // even wasm-bindgen's glue.
        let imports: Vec<_> = module
            .imports()
            .map(|i| format!("{}.{}", i.module(), i.name()))
            .collect();
        assert_eq!(imports, ["env.zone_offset"], "the module's imports");
        let mut linker = Linker::new(&engine);
        linker
            .func_wrap("env", "zone_offset", zone_offset)
            .expect("the import");
        let mut store = Store::new(&engine, ());
        let instance = linker
            .instantiate(&mut store, &module)
            .expect("the module instantiates");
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

/// The module's import: the offset of the zone named at `name` at the
/// instant `seconds`, or `i32::MIN` for no zone.
fn zone_offset(mut caller: Caller<'_, ()>, name: u32, len: u32, seconds: i64) -> i32 {
    let memory = caller
        .get_export("memory")
        .and_then(|e| e.into_memory())
        .expect("a memory");
    let bytes = &memory.data(&caller)[name as usize..][..len as usize];
    let name = std::str::from_utf8(bytes).expect("a UTF-8 name");
    jiff::tz::TimeZone::get(name)
        .ok()
        .zip(jiff::Timestamp::from_second(seconds).ok())
        .map_or(i32::MIN, |(zone, at)| zone.to_offset(at).seconds())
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
    // Named zones come from the host and give the native values: across a
    // change to summer time, at a half hour, in local mean time, with a
    // name in another case, in UTC, and for a name that is no zone.
    let zones: Vec<String> = [
        "timestamp('2026-03-29T00:59:59Z').getHours('Europe/Berlin')",
        "timestamp('2026-03-29T01:00:00Z').getHours('Europe/Berlin')",
        "timestamp('2026-01-01T12:00:00Z').getMinutes('Asia/Kolkata')",
        "timestamp('1890-01-01T00:00:00Z').getSeconds('Europe/Amsterdam')",
        "timestamp('2026-07-01T03:00:00Z').getDayOfWeek('america/los_angeles')",
        "timestamp('0001-01-01T00:00:00Z').getFullYear('America/New_York')",
        "timestamp('2026-01-01T00:00:00Z').getHours('UTC')",
        "timestamp('2026-01-01T00:00:00Z').getHours('+05:30')",
        "timestamp('2026-01-01T00:00:00Z').getHours('Mars/Olympus')",
    ]
    .map(String::from)
    .into();
    let request = json!({ "expressions": zones });
    let native = evaluate(&request);
    assert_eq!(native["results"][1]["value"], "3", "summer time: {native}");
    assert!(native["results"][8]["error"].is_string(), "{native}");
    assert_eq!(guest.call(&request), native);
    // A request the module cannot read gets an error, not a trap.
    assert!(guest.call(&json!({}))["error"].is_string());
    assert!(guest.call(&json!({"expressions": ["1 +"]}))["results"][0]["error"].is_string());
}

#[test]
fn text_with_expressions_is_described_by_its_utf_16_units() {
    let mut guest = Guest::new(&module());
    let text = "é😀 ${{ deps.db.h }} ${{ deps.queue.uri }} ${{ x }}";
    let request = json!({
        "text": text,
        "resources": {"db": ["host", "port"], "queue": null},
        "cursor": 17,
        "at": 9,
        "visible": {"db": {"host": "x", "port": null}, "queue": null},
    });
    let native = answer(&request);
    assert_eq!(guest.call(&request), native);
    let units: Vec<u16> = text.encode_utf16().collect();
    let at = |span: &Json| {
        let end = |i: usize| usize::try_from(span[i].as_u64().expect("a unit")).expect("small");
        String::from_utf16(&units[end(0)..end(1)]).expect("whole characters")
    };
    let faults: Vec<_> = native["faults"]
        .as_array()
        .expect("faults")
        .iter()
        .map(|f| (f["kind"].as_str().expect("a kind"), at(&f["span"])))
        .collect();
    assert_eq!(
        faults,
        [
            ("output", "deps.db.h".to_owned()),
            ("unknown", "deps.queue.uri".to_owned()),
            ("name", "x".to_owned()),
        ]
    );
    assert_eq!(at(&native["marks"][0]["span"]), "${{");
    let suggestions = &native["suggestions"];
    assert_eq!(at(&suggestions["typed"]), "h");
    assert_eq!(suggestions["eager"], true);
    assert_eq!(
        suggestions["options"][0],
        json!({
            "kind": "output", "label": "host", "insert": "host", "cursor": 4,
            "span": [16, 17], "resource": "db", "key": "host",
        })
    );
    let meaning = &native["meaning"];
    assert_eq!(meaning["kind"], "output");
    assert_eq!(at(&meaning["span"]), "deps.db.h");
    assert_eq!(
        native["preview"],
        json!([
            {"kind": "text", "text": "é😀 "}, {"kind": "unknown"},
            {"kind": "text", "text": " "}, {"kind": "unknown"},
            {"kind": "text", "text": " "}, {"kind": "unknown"},
        ])
    );
    // What it cannot read gets an error, not a trap.
    for wrong in [
        json!({"text": "a", "at": -1}),
        json!({"text": "a", "visible": {"db": ["host"]}}),
        json!({"text": 1}),
        json!({"text": "a", "cursor": 2}),
        json!({"text": "a", "resources": []}),
    ] {
        assert!(guest.call(&wrong)["error"].is_string(), "{wrong}");
    }
}
