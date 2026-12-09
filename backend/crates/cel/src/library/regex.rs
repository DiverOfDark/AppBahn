//! Kubernetes' regex library: `find` and `findAll`. Patterns are RE2 syntax,
//! which the `regex` crate reads, and match in linear time.

use cel_core::{CelType, FunctionDecl, OverloadDecl, Value as V};

use super::{fail, implement, int, method, string, string_list};

fn compile(pattern: &str) -> Result<regex::Regex, V> {
    regex::Regex::new(pattern).map_err(|e| fail(format!("error parsing regexp: {e}")))
}

/// The first `limit` matches, or all of them for a negative limit.
fn find_all(s: &str, pattern: &str, limit: i64) -> V {
    match compile(pattern) {
        Ok(re) => {
            let limit = usize::try_from(limit).unwrap_or(usize::MAX);
            string_list(re.find_iter(s).take(limit).map(|m| m.as_str()))
        }
        Err(e) => e,
    }
}

pub(super) fn declare(f: &mut Vec<FunctionDecl>) {
    f.push(method(
        "find",
        "string_find_string",
        vec![CelType::String, CelType::String],
        CelType::String,
        |a| {
            let (s, pattern) = (string(&a[0])?, string(&a[1])?);
            Some(match compile(pattern) {
                Ok(re) => V::String(re.find(s).map_or("", |m| m.as_str()).into()),
                Err(e) => e,
            })
        },
    ));
    let list_of_strings = || CelType::list(CelType::String);
    f.push(
        FunctionDecl::new("findAll")
            .with_overload(implement(
                "findAll",
                OverloadDecl::method(
                    "string_find_all_string",
                    vec![CelType::String, CelType::String],
                    list_of_strings(),
                ),
                |a| Some(find_all(string(&a[0])?, string(&a[1])?, -1)),
            ))
            .with_overload(implement(
                "findAll",
                OverloadDecl::method(
                    "string_find_all_string_int",
                    vec![CelType::String, CelType::String, CelType::Int],
                    list_of_strings(),
                ),
                |a| Some(find_all(string(&a[0])?, string(&a[1])?, int(&a[2])?)),
            )),
    );
}
