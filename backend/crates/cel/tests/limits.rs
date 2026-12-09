//! An expression cannot run on, exhaust memory or overflow the stack: its
//! work is bounded by a budget of steps, and its nesting by `MAX_NESTING`.

mod support;

use std::time::{Duration, Instant};

use appbahn_cel::{Bindings, DEFAULT_WORK_BUDGET, Env, EvalError, MAX_NESTING, Type, Value};
use support::corpus::Corpus;

fn list_env() -> (Env, Bindings) {
    let env = Env::new([("l", Type::List(Box::new(Type::Int))), ("s", Type::String)])
        .expect("the environment builds");
    let bindings = Bindings::new()
        .with("l", Value::List((0..1_000).map(Value::Int).collect()))
        .with("s", Value::String("a".repeat(1_000)));
    (env, bindings)
}

/// `inner` inside `levels` of `cel.bind(v<i>, <step of the previous>, ...)`.
fn binds(levels: usize, step: impl Fn(&str) -> String, first: &str) -> String {
    let mut expr = String::new();
    let mut previous = first.to_string();
    for i in 0..levels {
        expr += &format!("cel.bind(v{i}, {}, ", step(&previous));
        previous = format!("v{i}");
    }
    expr + &format!("size({previous})") + &")".repeat(levels)
}

#[test]
fn an_expression_over_the_budget_stops_with_an_error_naming_the_limit() {
    let (env, bindings) = list_env();
    let runaway = [
        // A comprehension nested three deep over 1,000 elements: 10^9
        // iterations.
        "l.exists(a, l.exists(b, l.exists(c, a + b + c < 0)))".to_string(),
        // A list that doubles 40 times.
        binds(40, |v| format!("{v} + {v}"), "l"),
        // A string that grows a thousandfold at each step.
        binds(4, |v| format!("{v}.replace('a', s)"), "s"),
        // A result holding one list 2^40 times, which is cheap to build and
        // costly to hand back.
        binds(40, |v| format!("[{v}, {v}]"), "l").replace("size(v39)", "v39"),
    ];
    for expr in &runaway {
        let program = env
            .compile(expr)
            .unwrap_or_else(|e| panic!("{expr} compiles: {e}"));
        let start = Instant::now();
        let error = program.eval(&bindings).expect_err(expr);
        assert_eq!(
            error,
            EvalError::WorkLimit {
                budget: DEFAULT_WORK_BUDGET
            },
            "{expr}"
        );
        assert_eq!(
            error.to_string(),
            "the expression exceeded its work limit of 1000000 steps"
        );
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{expr} ran {:?} before it stopped",
            start.elapsed()
        );
    }

    // The same expressions within their budget run to the end.
    let one_deep = env.compile("l.exists(a, a < 0)").expect("compiles");
    assert_eq!(one_deep.eval(&bindings), Ok(Value::Bool(false)));
    let program = env
        .compile("l.exists(a, l.exists(b, a + b < 0))")
        .expect("compiles");
    assert!(matches!(
        program.eval(&bindings),
        Err(EvalError::WorkLimit { .. })
    ));
    assert_eq!(
        program.eval_with_budget(&bindings, 100_000_000),
        Ok(Value::Bool(false))
    );

    // Every corpus entry evaluates within a tenth of the default budget.
    let corpus = Corpus::load();
    let mut over = Vec::new();
    for (case, environment) in corpus.values() {
        let program = environment.env.compile(&case.expr).expect("compiles");
        if let Err(e) = program.eval_with_budget(&environment.bindings, DEFAULT_WORK_BUDGET / 10) {
            over.push(format!("{:?}: {e}", case.name));
        }
    }
    assert!(over.is_empty(), "{}", over.join("\n"));
}

#[test]
fn a_small_budget_counts_nodes_and_built_values() {
    let env = Env::new([("x", Type::Int)]).expect("the environment builds");
    let bindings = Bindings::new().with("x", Value::Int(1));
    // `x + 1` is three nodes.
    let add = env.compile("x + 1").expect("compiles");
    assert_eq!(add.eval_with_budget(&bindings, 4), Ok(Value::Int(2)));
    assert!(add.eval_with_budget(&bindings, 2).is_err());
    // A 100-byte string built by an operator costs its bytes.
    let text = env
        .compile("'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' + 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'")
        .expect("compiles");
    assert!(text.eval_with_budget(&bindings, 50).is_err());
    assert!(text.eval_with_budget(&bindings, 200).is_ok());
}

/// Builds an expression `levels` deep of one shape around `x`.
type Shape = fn(usize) -> String;

const SHAPES: [(&str, Shape); 10] = [
    ("parentheses", |n| {
        format!("{}x{}", "(".repeat(n), ")".repeat(n))
    }),
    ("additions in parentheses", |n| {
        format!("{}x{}", "x + (".repeat(n), ")".repeat(n))
    }),
    ("a chain of additions", |n| vec!["x"; n].join(" + ")),
    ("negations", |n| format!("{}x", "-".repeat(n))),
    ("lists", |n| format!("{}x{}", "[".repeat(n), "]".repeat(n))),
    ("calls", |n| {
        format!("{}x{}", "int(".repeat(n), ")".repeat(n))
    }),
    ("conditionals", |n| format!("{}x", "x > 0 ? x : ".repeat(n))),
    ("macros", |n| {
        format!("{}x{}", "[1].map(y, ".repeat(n), ")".repeat(n))
    }),
    ("bindings", |n| {
        format!("{}x{}", "cel.bind(y, x, ".repeat(n), ")".repeat(n))
    }),
    ("selections", |n| format!("m{}", ".a".repeat(n))),
];

#[test]
fn every_shape_works_up_to_the_nesting_limit_and_fails_past_it() {
    let env = Env::new([
        ("x", Type::Int),
        ("m", Type::Map(Box::new(Type::String), Box::new(Type::Dyn))),
    ])
    .expect("the environment builds");
    let bindings = Bindings::new()
        .with("x", Value::Int(1))
        .with("m", Value::Map(Default::default()));
    for (name, shape) in SHAPES {
        // The deepest of this shape that compiles; it evaluates without
        // overflowing a test thread's stack.
        let deepest = (1..=MAX_NESTING * 2)
            .take_while(|n| env.compile(&shape(*n)).is_ok())
            .last()
            .unwrap_or(0);
        assert!(deepest >= 8, "{name}: only {deepest} levels compile");
        let program = env.compile(&shape(deepest)).expect("compiles");
        let _ = program.eval(&bindings);
        let error = env.compile(&shape(deepest + 1)).expect_err(name);
        assert!(
            error.to_string().contains("nests deeper than 64 levels"),
            "{name} at {}: {error}",
            deepest + 1
        );
        // Far past the limit, the parser stops as soon.
        let error = env.compile(&shape(5_000)).expect_err(name);
        assert!(
            error.to_string().contains("nests deeper than 64 levels"),
            "{name}: {error}"
        );
    }
}
