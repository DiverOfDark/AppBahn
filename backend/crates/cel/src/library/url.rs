//! Kubernetes' URL library: `url(string)`, `isURL(string)` and the getters.

use cel_core::{CelType, FunctionDecl, MapKey, Value as V};

use super::{Lib, URL, fallible, get, global, lib, method, string, string_list, t};
use crate::k8s::url::{self, Url};

fn u(v: &V) -> Option<&Url> {
    match get(v) {
        Some(Lib::Url(u)) => Some(u),
        _ => None,
    }
}

/// A getter of a URL's part.
type Getter = fn(&Url) -> String;

pub(super) fn declare(f: &mut Vec<FunctionDecl>) {
    f.push(global(
        "url",
        "string_to_url",
        vec![CelType::String],
        t(URL),
        |a| Some(fallible(Url::parse(string(&a[0])?), |u| lib(Lib::Url(u)))),
    ));
    f.push(global(
        "isURL",
        "is_url_string",
        vec![CelType::String],
        CelType::Bool,
        |a| Some(V::Bool(url::is_url(string(&a[0])?))),
    ));
    let getters: [(&str, Getter); 5] = [
        ("getScheme", Url::get_scheme),
        ("getHost", Url::get_host),
        ("getHostname", Url::get_hostname),
        ("getPort", Url::get_port),
        ("getEscapedPath", Url::get_escaped_path),
    ];
    for (name, part) in getters {
        f.push(method(
            name,
            &format!("url_{name}"),
            vec![t(URL)],
            CelType::String,
            move |a| Some(V::String(part(u(&a[0])?).into())),
        ));
    }
    f.push(method(
        "getQuery",
        "url_get_query",
        vec![t(URL)],
        CelType::map(CelType::String, CelType::list(CelType::String)),
        |a| {
            let query = u(&a[0])?.get_query();
            Some(V::map(query.into_iter().map(|(k, vs)| {
                (
                    MapKey::String(k.into()),
                    string_list(vs.iter().map(String::as_str)),
                )
            })))
        },
    ));
}
