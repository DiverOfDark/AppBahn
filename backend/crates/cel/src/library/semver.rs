//! Kubernetes' semver library: `semver(string)`, `isSemver(string)` and the
//! version methods.

use cel_core::{CelType, FunctionDecl, OverloadDecl, Value as V};

use super::{Lib, SEMVER, boolean, fallible, get, implement, lib, method, ordering, string, t};
use crate::k8s::semver::{self, Semver};

fn s(v: &V) -> Option<&Semver> {
    match get(v) {
        Some(Lib::Semver(s)) => Some(s),
        _ => None,
    }
}

/// A part of a version.
type Part = fn(&Semver) -> i64;

pub(super) fn declare(f: &mut Vec<FunctionDecl>) {
    let ty = || t(SEMVER);
    f.push(
        FunctionDecl::new("semver")
            .with_overload(implement(
                "semver",
                OverloadDecl::function("string_to_semver", vec![CelType::String], ty()),
                |a| {
                    let v = string(&a[0])?;
                    Some(fallible(Semver::parse(v), |s| lib(Lib::Semver(s))))
                },
            ))
            .with_overload(implement(
                "semver",
                OverloadDecl::function(
                    "string_bool_to_semver",
                    vec![CelType::String, CelType::Bool],
                    ty(),
                ),
                |a| {
                    let (v, normalize) = (string(&a[0])?, boolean(&a[1])?);
                    Some(fallible(Semver::parse_with(v, normalize), |s| {
                        lib(Lib::Semver(s))
                    }))
                },
            )),
    );
    f.push(
        FunctionDecl::new("isSemver")
            .with_overload(implement(
                "isSemver",
                OverloadDecl::function("is_semver_string", vec![CelType::String], CelType::Bool),
                |a| Some(V::Bool(semver::is_semver(string(&a[0])?))),
            ))
            .with_overload(implement(
                "isSemver",
                OverloadDecl::function(
                    "is_semver_string_bool",
                    vec![CelType::String, CelType::Bool],
                    CelType::Bool,
                ),
                |a| {
                    let (v, normalize) = (string(&a[0])?, boolean(&a[1])?);
                    Some(V::Bool(semver::is_semver_normalized(v, normalize)))
                },
            )),
    );
    let parts: [(&str, Part); 3] = [
        ("major", Semver::major),
        ("minor", Semver::minor),
        ("patch", Semver::patch),
    ];
    for (name, part) in parts {
        f.push(method(
            name,
            &format!("semver_{name}"),
            vec![ty()],
            CelType::Int,
            move |a| Some(V::Int(part(s(&a[0])?))),
        ));
    }
    ordering(f, SEMVER, "semver", s);
}
