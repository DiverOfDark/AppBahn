//! The CEL engine's integration tests, in one binary, so they link once.

mod support;

mod conformance;
mod corpus;
mod determinism;
mod differential;
mod limits;
mod no_panics;
