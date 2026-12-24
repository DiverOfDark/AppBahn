# Patches

A copy of `cel-core-nodeve` 0.5.2 from crates.io (a fork of `cel-core` 0.5.1,
MIT OR Apache-2.0), with the changes below. The crate's own unit tests pass,
with the new ones the changes add.

Packaging:

- `Cargo.toml` is written by hand instead of the normalized one crates.io
  ships: no examples, `publish = false`, and `[lints] workspace = true`, so
  the backend's lints cover the crate.
- `regex` is built without its `perf` feature: slower matching, half the
  regex code in the WebAssembly module.
- `LICENSE-MIT` and `LICENSE-APACHE` are the texts of the fork's repository
  (github.com/nodeve-com/cel-core), which the published crate leaves out.

## Checker

- `checker/check.rs`, `check_comprehension`: a macro over a value that is not
  a list, a map or `dyn` (`params.instances.all(i, i > 0)` with an int) is a
  check error, with cel-go's message. Before, the range became `dyn` and the
  expression checked.
- `checker/overload.rs`, `is_value_type`: messages, enums and abstract types
  (the Kubernetes library types are abstract types) fail an overload whose
  type parameter they would bind against another type, as value types
  already did. `quantity(x) == '20Gi'` is a check error, as in cel-go.
- `checker/overload.rs`, `try_match_overload`: a type parameter that no
  argument binds becomes a free type variable that later uses bind, as in
  cel-go.
- `ext/optionals_ext.rs`: `optional.none()` is `optional<T>`, not
  `optional<dyn>`, so `optional.none().orValue(1)` checks to `int`.

## Interpreter

- `eval/operators.rs`: `<`, `<=`, `>` and `>=` with a NaN operand give false,
  not a "no matching overload" error.
- `eval/value.rs`, `Duration`: the range is protobuf's, ±315,576,000,000
  seconds and 999,999,999 nanoseconds, not one second less than the span of
  the timestamp range; `Duration::new` normalizes the nanoseconds to the sign
  of the seconds, so equal durations compare equal.

## Time

- `chrono` and `chrono-tz`, both unmaintained, are gone. `eval/time.rs`
  parses RFC 3339 itself, strictly as Go does (a leap second, a missing
  offset or a fraction of more than nine digits is an error), and computes
  calendar fields with Howard Hinnant's algorithms; `jiff`'s bundled time zone
  database gives the offset of an IANA zone. `Timestamp::to_datetime_utc`
  returns those fields, and `Timestamp::from_datetime`,
  `Duration::to_chrono` and `Duration::from_chrono` are removed.
- The time zone database is the feature `tzdb`, on by default. A build
  without it (the WebAssembly module, which a browser downloads) takes a
  named zone's offsets from its host: `time::set_zone_offsets` registers a
  function from a name and an instant to an offset, which `parse_timezone`
  asks after the database and the fixed offsets.

## Limits

- `parser/parse.rs`: an expression nests at most `MAX_NESTING` (64) levels,
  twice what the CEL specification requires every implementation to take.
  The parser counts its own recursion, measures each chain it builds in a
  loop (`a + b + c`, `a.b.c`, `f().g()`) as the chain grows, and checks the
  whole tree once parsed, without recursion. Deeper input is a parse error
  instead of a stack overflow in the parser, the checker, the evaluator or
  when the tree is dropped.
- `eval/evaluator.rs`, `Budget`: an evaluation may be given a budget of
  steps, with `Program::eval_with_budget`. Each node evaluated takes one, and
  each byte, element or entry an operator or function returns takes one
  more. When the steps run out, every node evaluates to an error.

## Dispatch

- `eval/evaluator.rs`, `call_function`: every overload is tried, and the
  first success wins, as before. When none succeeds, the error is the first
  that is not "no matching overload", so a library function's own error (a
  malformed quantity) reaches the user instead of a generic one.

## API

- `env.rs`: `Env::add_type_constant` is public, for the `optional_type`
  constant an environment with the optionals extension, and not every other
  extension, needs.
