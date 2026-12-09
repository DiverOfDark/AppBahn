//! The corpus: each expression compiles to its type and evaluates to its
//! value, and each ill-typed one fails to compile with an error naming the
//! fault.

mod support;

use support::corpus::{Case, Corpus, Expect};

/// Runs `check` on every case and fails with every failure listed.
fn each(cases: &[&Case], corpus: &Corpus, check: impl Fn(&Case, &Corpus) -> Result<(), String>) {
    let failures: Vec<_> = cases
        .iter()
        .filter_map(|case| {
            check(case, corpus)
                .err()
                .map(|e| format!("{} {:?} ({}): {e}", case.file, case.name, case.expr))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn compiles(case: &Case, corpus: &Corpus) -> Result<(), String> {
    let env = &corpus.environments[&case.env].env;
    match (&case.expect, env.compile(&case.expr)) {
        (Expect::Value { ty, .. }, Ok(p)) if p.result_type().to_string() == *ty => Ok(()),
        (Expect::Value { ty, .. }, Ok(p)) => {
            Err(format!("type {}, expected {ty}", p.result_type()))
        }
        (Expect::Value { .. }, Err(e)) => Err(format!("does not compile:\n{e}")),
        (Expect::Error(text), Err(e)) if e.to_string().contains(text.as_str()) => Ok(()),
        (Expect::Error(text), Err(e)) => Err(format!("the error does not name {text:?}:\n{e}")),
        (Expect::Error(_), Ok(p)) => Err(format!("compiles, to {}", p.result_type())),
    }
}

fn evaluates(case: &Case, corpus: &Corpus) -> Result<(), String> {
    let Expect::Value { literal, .. } = &case.expect else {
        return Ok(());
    };
    let environment = &corpus.environments[&case.env];
    let program = environment
        .env
        .compile(&case.expr)
        .map_err(|e| e.to_string())?;
    let value = program
        .eval(&environment.bindings)
        .map_err(|e| e.to_string())?;
    if value.to_string() == *literal {
        Ok(())
    } else {
        Err(format!("{value}, expected {literal}"))
    }
}

#[test]
fn well_typed_expressions_compile_and_ill_typed_ones_name_the_fault() {
    let corpus = Corpus::load();
    let cases: Vec<_> = corpus.cases.iter().collect();
    let ill_typed = cases
        .iter()
        .filter(|c| matches!(c.expect, Expect::Error(_)))
        .count();
    assert!(
        ill_typed >= 30,
        "the corpus has {ill_typed} ill-typed cases"
    );
    each(&cases, &corpus, compiles);
}

#[test]
fn every_expression_evaluates_to_its_value() {
    let corpus = Corpus::load();
    let cases: Vec<_> = corpus.cases.iter().collect();
    assert!(cases.len() >= 130, "the corpus has {} cases", cases.len());
    each(&cases, &corpus, evaluates);
}

#[test]
fn the_kubernetes_libraries_check_and_evaluate() {
    let corpus = Corpus::load();
    let cases: Vec<_> = corpus
        .cases
        .iter()
        .filter(|c| c.library.is_some())
        .collect();
    for library in [
        "quantity", "lists", "regex", "url", "ip", "cidr", "format", "semver",
    ] {
        let n = cases
            .iter()
            .filter(|c| c.library.as_deref() == Some(library))
            .count();
        assert!(n >= 3, "the corpus has {n} cases of the {library} library");
    }
    each(&cases, &corpus, |c, k| {
        compiles(c, k).and_then(|()| evaluates(c, k))
    });
}
