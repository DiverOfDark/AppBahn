//! `quantity(string)`, `isQuantity(string)` and the quantity methods.

use cel_core::{CelType, FunctionDecl, OverloadDecl, Value as V};

use super::{
    Lib, QUANTITY, fallible, get, global, implement, int, lib, method, ordering, string, t,
};
use crate::k8s::quantity::{self, Quantity};

fn q(v: &V) -> Option<&Quantity> {
    match get(v) {
        Some(Lib::Quantity(q)) => Some(q),
        _ => None,
    }
}

fn quantity_value(r: Result<Quantity, String>) -> V {
    fallible(r, |q| lib(Lib::Quantity(q)))
}

pub(super) fn declare(f: &mut Vec<FunctionDecl>) {
    let ty = || t(QUANTITY);
    f.push(global(
        "quantity",
        "string_to_quantity",
        vec![CelType::String],
        ty(),
        |a| Some(quantity_value(Quantity::parse(string(&a[0])?))),
    ));
    f.push(global(
        "isQuantity",
        "is_quantity_string",
        vec![CelType::String],
        CelType::Bool,
        |a| Some(V::Bool(quantity::is_quantity(string(&a[0])?))),
    ));
    f.push(method(
        "sign",
        "quantity_sign",
        vec![ty()],
        CelType::Int,
        |a| Some(V::Int(q(&a[0])?.sign())),
    ));
    f.push(method(
        "isInteger",
        "quantity_is_integer",
        vec![ty()],
        CelType::Bool,
        |a| Some(V::Bool(q(&a[0])?.is_integer())),
    ));
    f.push(method(
        "asInteger",
        "quantity_get_int",
        vec![ty()],
        CelType::Int,
        |a| Some(fallible(q(&a[0])?.as_integer(), V::Int)),
    ));
    f.push(method(
        "asApproximateFloat",
        "quantity_get_float",
        vec![ty()],
        CelType::Double,
        |a| Some(V::Double(q(&a[0])?.as_approximate_float())),
    ));
    for (name, sum) in [("add", true), ("sub", false)] {
        f.push(
            FunctionDecl::new(name)
                .with_overload(implement(
                    name,
                    OverloadDecl::method(format!("quantity_{name}"), vec![ty(), ty()], ty()),
                    move |a| {
                        let (x, y) = (q(&a[0])?, q(&a[1])?);
                        Some(quantity_value(if sum { x.add(y) } else { x.sub(y) }))
                    },
                ))
                .with_overload(implement(
                    name,
                    OverloadDecl::method(
                        format!("quantity_{name}_int"),
                        vec![ty(), CelType::Int],
                        ty(),
                    ),
                    move |a| {
                        let (x, y) = (q(&a[0])?, int(&a[1])?);
                        Some(quantity_value(if sum {
                            x.add_int(y)
                        } else {
                            x.sub_int(y)
                        }))
                    },
                )),
        );
    }
    ordering(f, QUANTITY, "quantity", q);
}
