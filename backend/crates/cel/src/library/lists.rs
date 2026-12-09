//! Kubernetes' lists library: `isSorted`, `sum`, `min`, `max`, `indexOf` and
//! `lastIndexOf` on lists of comparable values.

use std::cmp::Ordering;

use cel_core::{CelType, FunctionDecl, OverloadDecl, Value as V};

use super::{Lib, fail, get, implement, list};

/// Orders two values of a type the library compares: numbers of one kind,
/// strings, bytes, booleans, timestamps, durations, quantities and versions.
fn compare(a: &V, b: &V) -> Option<Ordering> {
    match (a, b) {
        (V::Int(x), V::Int(y)) => Some(x.cmp(y)),
        (V::UInt(x), V::UInt(y)) => Some(x.cmp(y)),
        (V::Double(x), V::Double(y)) => x.partial_cmp(y),
        (V::String(x), V::String(y)) => Some(x.cmp(y)),
        (V::Bytes(x), V::Bytes(y)) => Some(x.cmp(y)),
        (V::Bool(x), V::Bool(y)) => Some(x.cmp(y)),
        (V::Timestamp(x), V::Timestamp(y)) => Some((x.seconds, x.nanos).cmp(&(y.seconds, y.nanos))),
        (V::Duration(x), V::Duration(y)) => Some((x.seconds, x.nanos).cmp(&(y.seconds, y.nanos))),
        _ => match (get(a), get(b)) {
            (Some(Lib::Quantity(x)), Some(Lib::Quantity(y))) => Some(x.cmp(y)),
            (Some(Lib::Semver(x)), Some(Lib::Semver(y))) => Some(x.cmp(y)),
            _ => None,
        },
    }
}

/// The sum of a list of numbers or durations. An empty list sums to `0`,
/// as Kubernetes gives for a list of ints; the zero of another element type
/// only the checker knows.
fn sum(items: &[V]) -> Option<V> {
    let mut acc: Option<V> = None;
    for v in items {
        acc = Some(match (acc, v) {
            (None, v) => v.clone(),
            (Some(V::Int(x)), V::Int(y)) => match x.checked_add(*y) {
                Some(s) => V::Int(s),
                None => return Some(fail("integer overflow")),
            },
            (Some(V::UInt(x)), V::UInt(y)) => match x.checked_add(*y) {
                Some(s) => V::UInt(s),
                None => return Some(fail("unsigned integer overflow")),
            },
            (Some(V::Double(x)), V::Double(y)) => V::Double(x + y),
            (Some(V::Duration(x)), V::Duration(y)) => {
                let nanos = (i128::from(x.seconds) + i128::from(y.seconds)) * 1_000_000_000
                    + i128::from(x.nanos)
                    + i128::from(y.nanos);
                let d = cel_core::Duration::new(
                    (nanos / 1_000_000_000) as i64,
                    (nanos % 1_000_000_000) as i32,
                );
                if !d.is_valid() {
                    return Some(fail("duration out of range"));
                }
                V::Duration(d)
            }
            _ => return None,
        });
    }
    Some(acc.unwrap_or(V::Int(0)))
}

pub(super) fn declare(f: &mut Vec<FunctionDecl>) {
    let list_t = || CelType::list(CelType::type_param("T"));
    let elem_t = || CelType::type_param("T");
    let generic = |id: &str, params: Vec<CelType>, result: CelType| {
        OverloadDecl::method(id, params, result).with_type_params(vec!["T".into()])
    };
    f.push(FunctionDecl::new("isSorted").with_overload(implement(
        "isSorted",
        generic("list_is_sorted", vec![list_t()], CelType::Bool),
        |a| {
            let mut sorted = true;
            for w in list(&a[0])?.windows(2) {
                if compare(&w[0], &w[1])? == Ordering::Greater {
                    sorted = false;
                }
            }
            Some(V::Bool(sorted))
        },
    )));
    f.push(FunctionDecl::new("sum").with_overload(implement(
        "sum",
        generic("list_sum", vec![list_t()], elem_t()),
        |a| sum(list(&a[0])?),
    )));
    for (name, want) in [("min", Ordering::Less), ("max", Ordering::Greater)] {
        f.push(FunctionDecl::new(name).with_overload(implement(
            name,
            generic(&format!("list_{name}"), vec![list_t()], elem_t()),
            move |a| {
                let items = list(&a[0])?;
                let Some(mut best) = items.first() else {
                    return Some(fail(format!("{name} called on empty list")));
                };
                for v in &items[1..] {
                    if compare(v, best)? == want {
                        best = v;
                    }
                }
                Some(best.clone())
            },
        )));
    }
    for (name, id, last) in [
        ("indexOf", "list_index_of", false),
        ("lastIndexOf", "list_last_index_of", true),
    ] {
        f.push(FunctionDecl::new(name).with_overload(implement(
            name,
            generic(id, vec![list_t(), elem_t()], CelType::Int),
            move |a| {
                let items = list(&a[0])?;
                let found = if last {
                    items.iter().rposition(|v| *v == a[1])
                } else {
                    items.iter().position(|v| *v == a[1])
                };
                Some(V::Int(found.map_or(-1, |i| i as i64)))
            },
        )));
    }
}
