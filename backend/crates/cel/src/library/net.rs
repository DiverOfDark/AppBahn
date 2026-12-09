//! Kubernetes' IP and CIDR libraries: `ip(string)`, `cidr(string)`, their
//! checks and methods, and `string()` of an address or a range.

use std::sync::OnceLock;

use cel_core::{CelType, Env, FunctionDecl, MapActivation, OverloadDecl, Program, Value as V};

use super::{CIDR, IP, Lib, fail, fallible, get, global, implement, lib, method, string, t};
use crate::k8s::net::{self, Cidr, Ip};

fn ip(v: &V) -> Option<&Ip> {
    match get(v) {
        Some(Lib::Ip(i)) => Some(i),
        _ => None,
    }
}

fn cidr(v: &V) -> Option<&Cidr> {
    match get(v) {
        Some(Lib::Cidr(c)) => Some(c),
        _ => None,
    }
}

/// A test of an address.
type Test = fn(&Ip) -> bool;

pub(super) fn declare(f: &mut Vec<FunctionDecl>) {
    ips(f);
    cidrs(f);
    strings(f);
}

fn ips(f: &mut Vec<FunctionDecl>) {
    f.push(global(
        "ip",
        "string_to_ip",
        vec![CelType::String],
        t(IP),
        |a| Some(fallible(Ip::parse(string(&a[0])?), |i| lib(Lib::Ip(i)))),
    ));
    f.push(global(
        "isIP",
        "is_ip",
        vec![CelType::String],
        CelType::Bool,
        |a| Some(V::Bool(net::is_ip(string(&a[0])?))),
    ));
    f.push(global(
        "ip.isCanonical",
        "ip_is_canonical",
        vec![CelType::String],
        CelType::Bool,
        |a| Some(fallible(net::ip_is_canonical(string(&a[0])?), V::Bool)),
    ));
    f.push(method(
        "family",
        "ip_family",
        vec![t(IP)],
        CelType::Int,
        |a| Some(V::Int(ip(&a[0])?.family())),
    ));
    let tests: [(&str, Test); 5] = [
        ("isUnspecified", Ip::is_unspecified),
        ("isLoopback", Ip::is_loopback),
        ("isLinkLocalMulticast", Ip::is_link_local_multicast),
        ("isLinkLocalUnicast", Ip::is_link_local_unicast),
        ("isGlobalUnicast", Ip::is_global_unicast),
    ];
    for (name, test) in tests {
        f.push(method(
            name,
            &format!("ip_{name}"),
            vec![t(IP)],
            CelType::Bool,
            move |a| Some(V::Bool(test(ip(&a[0])?))),
        ));
    }
}

fn cidrs(f: &mut Vec<FunctionDecl>) {
    f.push(global(
        "cidr",
        "string_to_cidr",
        vec![CelType::String],
        t(CIDR),
        |a| Some(fallible(Cidr::parse(string(&a[0])?), |c| lib(Lib::Cidr(c)))),
    ));
    f.push(global(
        "isCIDR",
        "is_cidr",
        vec![CelType::String],
        CelType::Bool,
        |a| Some(V::Bool(net::is_cidr(string(&a[0])?))),
    ));
    f.push(
        FunctionDecl::new("containsIP")
            .with_overload(implement(
                "containsIP",
                OverloadDecl::method("cidr_contains_ip_ip", vec![t(CIDR), t(IP)], CelType::Bool),
                |a| Some(V::Bool(cidr(&a[0])?.contains_ip(ip(&a[1])?))),
            ))
            .with_overload(implement(
                "containsIP",
                OverloadDecl::method(
                    "cidr_contains_ip_string",
                    vec![t(CIDR), CelType::String],
                    CelType::Bool,
                ),
                |a| {
                    Some(fallible(
                        cidr(&a[0])?.contains_ip_str(string(&a[1])?),
                        V::Bool,
                    ))
                },
            )),
    );
    f.push(
        FunctionDecl::new("containsCIDR")
            .with_overload(implement(
                "containsCIDR",
                OverloadDecl::method("cidr_contains_cidr", vec![t(CIDR), t(CIDR)], CelType::Bool),
                |a| Some(V::Bool(cidr(&a[0])?.contains_cidr(cidr(&a[1])?))),
            ))
            .with_overload(implement(
                "containsCIDR",
                OverloadDecl::method(
                    "cidr_contains_cidr_string",
                    vec![t(CIDR), CelType::String],
                    CelType::Bool,
                ),
                |a| {
                    Some(fallible(
                        cidr(&a[0])?.contains_cidr_str(string(&a[1])?),
                        V::Bool,
                    ))
                },
            )),
    );
    f.push(method(
        "prefixLength",
        "cidr_prefix_length",
        vec![t(CIDR)],
        CelType::Int,
        |a| Some(V::Int(cidr(&a[0])?.prefix_length())),
    ));
    f.push(method(
        "masked",
        "cidr_masked",
        vec![t(CIDR)],
        t(CIDR),
        |a| Some(lib(Lib::Cidr(cidr(&a[0])?.masked()))),
    ));
    f.push(method("ip", "cidr_ip", vec![t(CIDR)], t(IP), |a| {
        Some(lib(Lib::Ip(cidr(&a[0])?.ip())))
    }));
}

/// `string()` of an address or a range. The interpreter runs a function's
/// overloads and falls back to the built-in conversions only for a function
/// with none, so these overloads hand every other value to the built-in
/// `string()`, compiled once on its own.
fn strings(f: &mut Vec<FunctionDecl>) {
    fn builtin(v: &V) -> V {
        static PROGRAM: OnceLock<Option<Program>> = OnceLock::new();
        let program = PROGRAM.get_or_init(|| {
            let env = Env::with_standard_library().with_variable("x", CelType::Dyn);
            env.compile("string(x)")
                .ok()
                .and_then(|ast| env.program(&ast).ok())
        });
        let Some(program) = program else {
            return fail("the built-in string() does not compile");
        };
        let mut activation = MapActivation::new();
        activation.insert("x", v.clone());
        program.eval(&activation)
    }
    fn convert(a: &[V]) -> Option<V> {
        Some(match get(&a[0]) {
            Some(Lib::Ip(i)) => V::String(i.to_string().into()),
            Some(Lib::Cidr(c)) => V::String(c.to_string().into()),
            _ => builtin(&a[0]),
        })
    }
    f.push(
        FunctionDecl::new("string")
            .with_overload(implement(
                "string",
                OverloadDecl::function("ip_to_string", vec![t(IP)], CelType::String),
                convert,
            ))
            .with_overload(implement(
                "string",
                OverloadDecl::function("cidr_to_string", vec![t(CIDR)], CelType::String),
                convert,
            )),
    );
}
