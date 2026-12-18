//! cel-spec's `simple` conformance tests, copied into `tests/data/cel-spec`.
//!
//! Counted: every test that needs no protobuf message, name or type, in every
//! file but those of extensions templates do not get. A counted test that
//! does not pass must be listed in `conformance-exceptions.toml` with the
//! reason; at most 5% may be, and none in the files of the operators,
//! comparisons, strings, lists, maps and macros templates use.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use crate::support::conformance::{self, Outcome};

/// The files with the operators, comparisons, strings, lists, maps and
/// macros templates use: no test in them may be listed.
const TEMPLATE_FILES: [&str; 10] = [
    "basic",
    "comparisons",
    "conversions",
    "fp_math",
    "integer_math",
    "lists",
    "logic",
    "macros",
    "macros2",
    "string",
];

/// Extensions templates do not get: their files are reported, not counted.
const OTHER_EXTENSIONS: [&str; 5] = [
    "block_ext",
    "encoders_ext",
    "lists_ext",
    "math_ext",
    "network_ext",
];

#[derive(Default)]
struct Tally {
    pass: usize,
    /// Did not pass: the test's id and why.
    not_passed: Vec<(String, String)>,
    /// Skipped as needing protobuf.
    protobuf: usize,
}

fn exceptions() -> BTreeMap<String, String> {
    let text = include_str!("../data/conformance-exceptions.toml");
    toml::from_str(text).expect("conformance-exceptions.toml reads")
}

#[test]
fn the_engine_passes_the_simple_conformance_tests() {
    let dir = crate::support::corpus::data().join("cel-spec");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("cel-spec's simple tests")
        .map(|e| e.expect("a directory entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "textproto"))
        .collect();
    files.sort();
    let exceptions = exceptions();
    let mut report = String::new();
    let mut problems = Vec::new();
    {
        let listed = exceptions;
        let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
        for path in &files {
            let file = path.file_stem().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(path).expect("a test file");
            let tally = tallies.entry(file.clone()).or_default();
            for test in conformance::read(&file, &text).expect("the file reads") {
                let id = format!("{file}/{}/{}", test.section, test.name);
                match conformance::outcome(&test) {
                    Outcome::Pass => tally.pass += 1,
                    Outcome::Skip(why) if conformance::needs_protobuf(&why) => tally.protobuf += 1,
                    Outcome::Fail(why) => tally.not_passed.push((id, format!("fails: {why}"))),
                    Outcome::Skip(why) => tally.not_passed.push((id, format!("skipped: {why}"))),
                }
            }
        }

        let counted = |file: &str| !OTHER_EXTENSIONS.contains(&file);
        let mut total = 0;
        let mut not_passed = BTreeSet::new();
        for (file, t) in tallies.iter().filter(|(f, _)| counted(f)) {
            total += t.pass + t.not_passed.len();
            for (id, why) in &t.not_passed {
                not_passed.insert(id.clone());
                if !listed.contains_key(id) {
                    problems.push(format!("{id} {why}, and is not listed"));
                }
                if TEMPLATE_FILES.contains(&file.as_str()) {
                    problems.push(format!("{id} in {file} {why}"));
                }
            }
        }
        for id in listed.keys().filter(|id| !not_passed.contains(*id)) {
            problems.push(format!("{id} is listed but passes"));
        }
        if not_passed.len() * 20 > total {
            problems.push(format!(
                "{} of {total} counted tests do not pass, over 5%",
                not_passed.len()
            ));
        }

        let _ = writeln!(
            report,
            "{total} counted tests, {} not passed and listed\n",
            not_passed.len()
        );
        let _ = writeln!(
            report,
            "| File | Counted | Passed | Not passed | Needs protobuf |\n| --- | --- | --- | --- | --- |"
        );
        for (file, t) in &tallies {
            let _ = writeln!(
                report,
                "| {file} | {} | {} | {} | {} |",
                if counted(file) { "yes" } else { "no" },
                t.pass,
                t.not_passed.len(),
                t.protobuf
            );
        }
        let _ = writeln!(report);
        for t in tallies.values() {
            for (id, why) in &t.not_passed {
                let _ = writeln!(report, "- {id}: {why}");
            }
        }
    }
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("conformance.md");
    std::fs::write(&out, &report).expect("the report writes");
    assert!(
        problems.is_empty(),
        "{}\nthe report: {}",
        problems.join("\n"),
        out.display()
    );
}
