//! The same expression with the same bindings gives the same value on every
//! run: from one compiled program, from programs compiled again in a new
//! environment, and on other threads, so no hash seed, cache or thread-local
//! state can change a value.

mod support;

use std::collections::BTreeSet;

use appbahn_cel::Env;
use support::corpus::Corpus;

#[test]
fn every_corpus_entry_gives_one_value_over_100_runs() {
    let corpus = Corpus::load();
    let mut failures = Vec::new();
    for (case, environment) in corpus.values() {
        let compile = |env: &Env| {
            env.compile(&case.expr)
                .unwrap_or_else(|e| panic!("{:?} compiles: {e}", case.name))
        };
        let shared = compile(&environment.env);
        let seen: BTreeSet<String> = std::thread::scope(|s| {
            let runs: Vec<_> = (0..100)
                .map(|turn| {
                    let shared = &shared;
                    s.spawn(move || {
                        let fresh;
                        let program = if turn % 10 == 0 {
                            let env = Env::new(
                                environment
                                    .vars
                                    .iter()
                                    .map(|(n, v)| (n.clone(), v.ty.clone())),
                            )
                            .expect("the environment builds");
                            fresh = compile(&env);
                            &fresh
                        } else {
                            shared
                        };
                        match program.eval(&environment.bindings) {
                            Ok(v) => v.to_string(),
                            Err(e) => format!("error: {e}"),
                        }
                    })
                })
                .collect();
            runs.into_iter().map(|r| r.join().expect("a run")).collect()
        });
        if seen.len() > 1 {
            failures.push(format!("{:?}: {seen:?}", case.name));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
