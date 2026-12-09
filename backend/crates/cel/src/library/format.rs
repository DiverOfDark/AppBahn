//! Kubernetes' format library: `format.<name>()`, `format.named(string)` and
//! `validate(string)`.

use cel_core::{CelType, FunctionDecl, OptionalValue, Value as V};

use super::{FORMAT, Lib, get, global, lib, method, string, string_list, t};
use crate::k8s::format::{self, NamedFormat};

pub(super) fn declare(f: &mut Vec<FunctionDecl>) {
    for named in NamedFormat::ALL {
        f.push(global(
            &format!("format.{}", named.cel_name()),
            &format!("format_{}", named.cel_name()),
            vec![],
            t(FORMAT),
            move |_| Some(lib(Lib::Format(named))),
        ));
    }
    f.push(global(
        "format.named",
        "format_named",
        vec![CelType::String],
        CelType::optional(t(FORMAT)),
        |a| {
            Some(V::Optional(match format::named(string(&a[0])?) {
                Some(n) => OptionalValue::Some(Box::new(lib(Lib::Format(n)))),
                None => OptionalValue::None,
            }))
        },
    ));
    f.push(method(
        "validate",
        "format_validate",
        vec![t(FORMAT), CelType::String],
        CelType::optional(CelType::list(CelType::String)),
        |a| {
            let Some(Lib::Format(n)) = get(&a[0]) else {
                return None;
            };
            let errors = n.validate(string(&a[1])?);
            Some(V::Optional(match errors {
                Some(errors) => {
                    OptionalValue::Some(Box::new(string_list(errors.iter().map(String::as_str))))
                }
                None => OptionalValue::None,
            }))
        },
    ));
}
