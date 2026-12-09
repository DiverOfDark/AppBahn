//! The Kubernetes CEL libraries, bound to the engine: declarations for the
//! checker and implementations for the interpreter, over the semantics in
//! `crate::k8s`. A library value, such as a quantity, is a message of its own
//! abstract type.
//!
//! The interpreter tries a function's overloads in turn and keeps the first
//! result that is not an error, so an implementation returns `None` for
//! arguments it does not take, which becomes "no matching overload", and an
//! error only for arguments it takes and fails on.

use std::any::Any;
use std::cmp::Ordering;

use cel_core::{CelType, EvalError, FunctionDecl, MessageValue, OverloadDecl, Value as V};

use crate::k8s::format::NamedFormat;
use crate::k8s::net::{Cidr, Ip};
use crate::k8s::quantity::Quantity;
use crate::k8s::semver::Semver;
use crate::k8s::url::Url;
use crate::value::{Opaque, quote};

mod format;
mod lists;
mod net;
mod quantity;
mod regex;
mod semver;
mod sets;
mod url;

pub(crate) const QUANTITY: &str = "kubernetes.Quantity";
pub(crate) const URL: &str = "kubernetes.URL";
pub(crate) const IP: &str = "net.IP";
pub(crate) const CIDR: &str = "net.CIDR";
pub(crate) const SEMVER: &str = "kubernetes.Semver";
pub(crate) const FORMAT: &str = "kubernetes.NamedFormat";

/// Every function the libraries add.
pub(crate) fn functions() -> Vec<FunctionDecl> {
    let mut f = Vec::new();
    quantity::declare(&mut f);
    lists::declare(&mut f);
    sets::declare(&mut f);
    regex::declare(&mut f);
    url::declare(&mut f);
    net::declare(&mut f);
    format::declare(&mut f);
    semver::declare(&mut f);
    f
}

/// A value of one of the libraries' types.
#[derive(Clone, Debug)]
enum Lib {
    Quantity(Quantity),
    Url(Url),
    Ip(Ip),
    Cidr(Cidr),
    Semver(Semver),
    Format(NamedFormat),
}

impl Lib {
    /// The value as Kubernetes prints it.
    fn text(&self) -> String {
        match self {
            Lib::Quantity(q) => q.canonical_string(),
            Lib::Url(u) => u.to_go_string(),
            Lib::Ip(i) => i.to_string(),
            Lib::Cidr(c) => c.to_string(),
            Lib::Semver(s) => s.to_string(),
            Lib::Format(f) => f.name().to_owned(),
        }
    }
}

impl MessageValue for Lib {
    fn type_name(&self) -> &str {
        match self {
            Lib::Quantity(_) => QUANTITY,
            Lib::Url(_) => URL,
            Lib::Ip(_) => IP,
            Lib::Cidr(_) => CIDR,
            Lib::Semver(_) => SEMVER,
            Lib::Format(_) => FORMAT,
        }
    }

    /// Kubernetes' `==` on library values: quantities and versions by value,
    /// addresses, ranges and URLs by what they print, formats by name.
    fn eq_message(&self, other: &dyn MessageValue) -> bool {
        let Some(other) = other.as_any().downcast_ref::<Lib>() else {
            return false;
        };
        match (self, other) {
            (Lib::Quantity(a), Lib::Quantity(b)) => a == b,
            (Lib::Url(a), Lib::Url(b)) => a == b,
            (Lib::Ip(a), Lib::Ip(b)) => a.to_string() == b.to_string(),
            (Lib::Cidr(a), Lib::Cidr(b)) => a.to_string() == b.to_string(),
            (Lib::Semver(a), Lib::Semver(b)) => a == b,
            (Lib::Format(a), Lib::Format(b)) => a.name() == b.name(),
            _ => false,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_boxed(&self) -> Box<dyn MessageValue> {
        Box::new(self.clone())
    }
}

/// A library value as an opaque value, or `None` for another message.
pub(crate) fn opaque(msg: &dyn MessageValue) -> Option<Opaque> {
    let lib = msg.as_any().downcast_ref::<Lib>()?;
    Some(Opaque::new(lib.type_name(), lib.text()))
}

/// The CEL expression that builds an opaque value again.
pub(crate) fn literal(o: &Opaque) -> String {
    let text = quote(o.text());
    match o.type_name() {
        QUANTITY => format!("quantity({text})"),
        URL => format!("url({text})"),
        IP => format!("ip({text})"),
        CIDR => format!("cidr({text})"),
        SEMVER => format!("semver({text})"),
        FORMAT => format!("format.named({text}).value()"),
        other => format!("<{other} {text}>"),
    }
}

// --- helpers for the declarations ----------------------------------------------

/// A library type.
fn t(name: &str) -> CelType {
    CelType::abstract_type(name, &[])
}

/// `overload` implemented by `f`; `f` returns `None` for arguments it does
/// not take.
fn implement<F>(name: &str, overload: OverloadDecl, f: F) -> OverloadDecl
where
    F: Fn(&[V]) -> Option<V> + Send + Sync + 'static,
{
    let name = name.to_owned();
    overload.with_impl(move |args| {
        f(args).unwrap_or_else(|| V::error(EvalError::no_matching_overload(&name)))
    })
}

/// A function `name(params...)` with one overload.
fn global<F>(name: &str, id: &str, params: Vec<CelType>, result: CelType, f: F) -> FunctionDecl
where
    F: Fn(&[V]) -> Option<V> + Send + Sync + 'static,
{
    FunctionDecl::new(name).with_overload(implement(
        name,
        OverloadDecl::function(id, params, result),
        f,
    ))
}

/// A method `receiver.name(params...)` with one overload; `params` starts
/// with the receiver's type.
fn method<F>(name: &str, id: &str, params: Vec<CelType>, result: CelType, f: F) -> FunctionDecl
where
    F: Fn(&[V]) -> Option<V> + Send + Sync + 'static,
{
    FunctionDecl::new(name).with_overload(implement(
        name,
        OverloadDecl::method(id, params, result),
        f,
    ))
}

/// `isLessThan`, `isGreaterThan` and `compareTo` on the library type
/// `name`, whose values `value` reads, with overload ids starting `prefix`.
fn ordering<T: Ord + 'static>(
    f: &mut Vec<FunctionDecl>,
    name: &str,
    prefix: &str,
    value: fn(&V) -> Option<&T>,
) {
    type Result = fn(Ordering) -> V;
    let ops: [(&str, &str, CelType, Result); 3] = [
        ("isLessThan", "less", CelType::Bool, |o| V::Bool(o.is_lt())),
        ("isGreaterThan", "greater", CelType::Bool, |o| {
            V::Bool(o.is_gt())
        }),
        ("compareTo", "compare_to", CelType::Int, |o| {
            V::Int(o as i64)
        }),
    ];
    for (method_name, id, result, to_value) in ops {
        f.push(method(
            method_name,
            &format!("{prefix}_{id}"),
            vec![t(name), t(name)],
            result,
            move |a| Some(to_value(value(&a[0])?.cmp(value(&a[1])?))),
        ));
    }
}

// --- helpers for the implementations -------------------------------------------

fn lib(l: Lib) -> V {
    V::Message(Box::new(l))
}

/// A failure of a function on arguments it takes, with Kubernetes' message.
fn fail(message: impl Into<String>) -> V {
    V::error(EvalError::invalid_argument(message.into()))
}

/// The value of `r`, or its error.
fn fallible<T>(r: Result<T, String>, f: impl FnOnce(T) -> V) -> V {
    match r {
        Ok(x) => f(x),
        Err(e) => fail(e),
    }
}

fn get(v: &V) -> Option<&Lib> {
    match v {
        V::Message(m) => m.as_any().downcast_ref::<Lib>(),
        _ => None,
    }
}

fn string(v: &V) -> Option<&str> {
    match v {
        V::String(s) => Some(s),
        _ => None,
    }
}

fn int(v: &V) -> Option<i64> {
    match v {
        V::Int(i) => Some(*i),
        _ => None,
    }
}

fn boolean(v: &V) -> Option<bool> {
    match v {
        V::Bool(b) => Some(*b),
        _ => None,
    }
}

fn list(v: &V) -> Option<&[V]> {
    match v {
        V::List(items) => Some(items),
        _ => None,
    }
}

fn string_list<'a>(items: impl IntoIterator<Item = &'a str>) -> V {
    V::List(
        items
            .into_iter()
            .map(|s| V::String(s.into()))
            .collect::<Vec<_>>()
            .into(),
    )
}
