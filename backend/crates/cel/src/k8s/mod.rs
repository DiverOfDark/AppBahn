//! The semantics of the Kubernetes CEL libraries, the functions Kubernetes
//! adds to CEL for validation rules, in plain Rust; `crate::library` binds
//! them to the engine. Every function follows the Go implementation in
//! Kubernetes (apiserver's CEL library and apimachinery's
//! `resource.Quantity`), error text included, except where a function's
//! documentation says otherwise.

pub(crate) mod format;
pub(crate) mod net;
pub(crate) mod quantity;
pub(crate) mod semver;
pub(crate) mod url;

mod goquote;
