//! AppBahn's CEL engine: expressions type-checked against the schemas of
//! Kubernetes objects and evaluated with the CEL libraries Kubernetes adds,
//! so a template's expressions mean what they would mean in a validation
//! rule. The same crate runs in the controller, the CLI and, compiled to
//! WebAssembly, the web console.
//!
//! 1. Type the variables, from OpenAPI v3 schemas with [`Type::from_schema`]
//!    or [`Type::from_resource_schema`].
//! 2. Build an [`Env`] with them, and compile expressions into
//!    [`Program`]s: a fault fails here, with its position.
//! 3. Bind values, from JSON with [`Value::from_json`], and evaluate. An
//!    evaluation is deterministic and bounded: the same bindings give the
//!    same value, and an expression stops at [`DEFAULT_WORK_BUDGET`] steps.
//!    Only a random function ([`Env::with_random`]) draws something else
//!    each time, from the source its evaluation is given.
//!
//! ```
//! use appbahn_cel::{Bindings, Env, Type, Value};
//! use serde_json::json;
//!
//! let schema = json!({"type": "object", "properties": {
//!     "instances": {"type": "integer"},
//!     "storage": {"type": "string"},
//! }});
//! let params = Type::from_schema("params", &schema);
//! let env = Env::new([("params", params.clone())])?;
//!
//! let program = env.compile(
//!     "params.instances > 1 && quantity(params.storage).isGreaterThan(quantity('5Gi'))",
//! )?;
//! assert_eq!(program.result_type(), &Type::Bool);
//!
//! let value = Value::from_json(&params, &json!({"instances": 3, "storage": "10Gi"}))?;
//! let bindings = Bindings::new().with("params", value);
//! assert_eq!(program.eval(&bindings)?, Value::Bool(true));
//!
//! let error = env.compile("params.replicas > 1").unwrap_err();
//! assert_eq!(
//!     error.to_string(),
//!     "ERROR: <input>:1:7: undefined field 'replicas' on type 'params'\n | params.replicas > 1\n | ......^"
//! );
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![deny(missing_docs)]

mod bridge;
mod complete;
mod env;
mod error;
pub mod expansion;
mod functions;
mod k8s;
mod library;
mod reads;
mod types;
mod value;

pub use cel_core::time::{ZoneOffsets, set_zone_offsets};
pub use complete::{
    Mark, MarkKind, Meaning, Suggestion, SuggestionKind, Suggestions, marks, meaning, suggest,
};
pub use env::{
    Bindings, DEFAULT_WORK_BUDGET, Env, Function, MAX_EXPRESSION_LENGTH, MAX_NESTING,
    MAX_RANDOM_LENGTH, Program, Random, free_variables,
};
pub use error::{CompileError, EnvError, EvalError, Issue, ValueError};
pub use reads::{Read, reads, reads_past_keys, skip_quoted};
pub use types::{ObjectType, Type, crd_schema};
pub use value::{Duration, Key, ObjectValue, Opaque, Timestamp, Value};
