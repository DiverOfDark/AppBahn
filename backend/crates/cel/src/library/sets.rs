//! cel-go's sets extension, which Kubernetes adds: `sets.contains`,
//! `sets.equivalent` and `sets.intersects` take lists as sets, with CEL's
//! equality, so `1`, `1u` and `1.0` are one element.

use cel_core::{CelType, FunctionDecl, OverloadDecl, Value as V};

use super::{implement, list};

/// Whether every element of `all` is in `of`.
fn contains(of: &[V], all: &[V]) -> bool {
    all.iter().all(|v| of.contains(v))
}

type SetOp = fn(&[V], &[V]) -> bool;

pub(super) fn declare(f: &mut Vec<FunctionDecl>) {
    let ops: [(&str, &str, SetOp); 3] = [
        ("sets.contains", "list_sets_contains_list", contains),
        ("sets.equivalent", "list_sets_equivalent_list", |a, b| {
            contains(a, b) && contains(b, a)
        }),
        ("sets.intersects", "list_sets_intersects_list", |a, b| {
            b.iter().any(|v| a.contains(v))
        }),
    ];
    for (name, id, op) in ops {
        let list_t = || CelType::list(CelType::type_param("T"));
        f.push(
            FunctionDecl::new(name).with_overload(implement(
                name,
                OverloadDecl::function(id, vec![list_t(), list_t()], CelType::Bool)
                    .with_type_params(vec!["T".into()]),
                move |a| Some(V::Bool(op(list(&a[0])?, list(&a[1])?))),
            )),
        );
    }
}
