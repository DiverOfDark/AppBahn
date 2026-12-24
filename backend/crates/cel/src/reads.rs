//! What an expression reads, found in its text: also in one that does not
//! parse yet.

use std::ops::Range;

/// The reads of an expression: each name at its root with the fields and
/// keys selected from it, so `db.spec['password'] + x` reads
/// `("db", ["spec", "password"])` and `("x", [])`. A name that is called,
/// such as `size(x)`, is not a read; quoted text is skipped. A read stops
/// at a key the expression computes, as in `db.spec[k]`, and at an escaped
/// one.
pub fn reads(expr: &str) -> Vec<(&str, Vec<String>)> {
    walk(expr, false)
        .into_iter()
        .map(|r| (r.root, r.path.into_iter().flatten().collect()))
        .collect()
}

/// A read of a name, as [`reads_past_keys`] finds it.
#[derive(Debug, PartialEq, Eq)]
pub struct Read<'a> {
    /// The name at its root.
    pub root: &'a str,
    /// The fields and keys selected from it, each `None` where the
    /// expression computes the key, as in `topics[params.topic]`.
    pub path: Vec<Option<String>>,
    /// Whether the expression only counts what it reads, tests that it is
    /// set or goes over its keys: `size(x)`, `x.size()`, `has(x)`, or a
    /// macro of one variable, such as `x.map(k, …)`, which over a map
    /// takes its keys.
    pub counted: bool,
    /// Where in the expression it stands: from its root past what it
    /// selects.
    pub span: Range<usize>,
}

/// The reads of an expression, as [`reads`] finds them, except that a read
/// goes on past a key the expression computes, which it gives as `None`:
/// `deps.topics[params.topic].outputs` reads `deps` at `topics`, any key
/// and `outputs`, and `params` at `topic`.
pub fn reads_past_keys(expr: &str) -> Vec<Read<'_>> {
    walk(expr, true)
}

pub(crate) fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The index just past the name that starts at `i`.
pub(crate) fn ident(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && is_ident(bytes[i]) {
        i += 1;
    }
    i
}

/// The index of the first byte from `i` that is not white space.
fn skip_space(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// The quoted key selected with the `[` at `open`, such as `['a.b']` or
/// the optional `[?'a.b']`, and the index just past its `]`; `None` for any
/// other key, and for one with an escape, such as `\u0061`, which names a
/// key other than the text.
fn quoted_key(expr: &str, open: usize) -> Option<(&str, usize)> {
    let bytes = expr.as_bytes();
    let mut start = skip_space(bytes, open + 1);
    if bytes.get(start) == Some(&b'?') {
        start = skip_space(bytes, start + 1);
    }
    let &q @ (b'\'' | b'"') = bytes.get(start)? else {
        return None;
    };
    let len = expr[start + 1..].find(q as char)?;
    let close = skip_space(bytes, start + 1 + len + 1);
    if bytes.get(close) != Some(&b']') {
        return None;
    }
    let key = &expr[start + 1..start + 1 + len];
    (!key.contains('\\')).then_some((key, close + 1))
}

/// The index of the bracket that closes the one at `open`, past nested
/// brackets and quoted text.
fn closing(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' => {
                i = skip_quoted(bytes, i);
                continue;
            }
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// How many arguments the call whose `(` is at `open` passes.
fn arguments(bytes: &[u8], open: usize) -> Option<usize> {
    let close = closing(bytes, open).filter(|&c| bytes[c] == b')')?;
    let (mut depth, mut commas, mut any) = (0usize, 0, false);
    let mut i = open + 1;
    while i < close {
        let b = bytes[i];
        any |= !b.is_ascii_whitespace();
        match b {
            b'\'' | b'"' => {
                i = skip_quoted(bytes, i);
                continue;
            }
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => commas += 1,
            _ => {}
        }
        i += 1;
    }
    Some(if any { commas + 1 } else { 0 })
}

/// Whether the read from `start` to `end` is only counted, tested or gone
/// over by its keys; see [`Read::counted`].
fn counted(bytes: &[u8], start: usize, end: usize) -> bool {
    // The one argument of size() or has().
    let before = bytes[..start].trim_ascii_end();
    if let Some(head) = before.strip_suffix(b"(") {
        let head = head.trim_ascii_end();
        let name_start = head.len() - head.iter().rev().take_while(|b| is_ident(**b)).count();
        let method = head[..name_start].trim_ascii_end().ends_with(b".");
        if matches!(&head[name_start..], b"size" | b"has")
            && !method
            && bytes.get(skip_space(bytes, end)) == Some(&b')')
        {
            return true;
        }
    }
    // The receiver of size() or of a macro of one variable.
    let dot = skip_space(bytes, end);
    if bytes.get(dot) != Some(&b'.') {
        return false;
    }
    let name = skip_space(bytes, dot + 1);
    let name_end = ident(bytes, name);
    let open = skip_space(bytes, name_end);
    if bytes.get(open) != Some(&b'(') {
        return false;
    }
    let Some(n) = arguments(bytes, open) else {
        return false;
    };
    match &bytes[name..name_end] {
        b"size" => n == 0,
        b"all" | b"exists" | b"exists_one" | b"existsOne" | b"filter" => n == 2,
        b"map" => n == 2 || n == 3,
        _ => false,
    }
}

/// The reads of an expression; past a key it computes too, with
/// `past_keys`.
pub(crate) fn walk(expr: &str, past_keys: bool) -> Vec<Read<'_>> {
    let bytes = expr.as_bytes();
    let mut out = Vec::new();
    let mut after_dot = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\'' | b'"' => {
                i = skip_quoted(bytes, i);
                after_dot = false;
            }
            b'.' => {
                after_dot = true;
                i += 1;
            }
            b'0'..=b'9' => {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.') {
                    i += 1;
                }
                after_dot = false;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                i = ident(bytes, i);
                let name = &expr[start..i];
                let quoted_prefix = matches!(bytes.get(i), Some(b'\'' | b'"'));
                let called = bytes.get(skip_space(bytes, i)) == Some(&b'(');
                if after_dot || quoted_prefix || called {
                    after_dot = false;
                    continue;
                }
                let mut path = Vec::new();
                // The reads in the keys the expression computes.
                let mut within = Vec::new();
                loop {
                    let next = skip_space(bytes, i);
                    match bytes.get(next) {
                        Some(b'.') => {
                            // A field, or an optional one: `.?field`.
                            let mut field = skip_space(bytes, next + 1);
                            if bytes.get(field) == Some(&b'?') {
                                field = skip_space(bytes, field + 1);
                            }
                            let end = ident(bytes, field);
                            if end == field || bytes.get(skip_space(bytes, end)) == Some(&b'(') {
                                break;
                            }
                            path.push(Some(expr[field..end].to_owned()));
                            i = end;
                        }
                        Some(b'[') => {
                            if let Some((key, after)) = quoted_key(expr, next) {
                                path.push(Some(key.to_owned()));
                                i = after;
                                continue;
                            }
                            // Without `past_keys`, the read stops at the
                            // object that holds the key, which is secret
                            // when any of its fields is.
                            let close = closing(bytes, next).filter(|&c| bytes[c] == b']');
                            let (true, Some(close)) = (past_keys, close) else {
                                break;
                            };
                            let inner = next + 1;
                            within.extend(walk(&expr[inner..close], true).into_iter().map(|r| {
                                Read {
                                    span: r.span.start + inner..r.span.end + inner,
                                    ..r
                                }
                            }));
                            path.push(None);
                            i = close + 1;
                        }
                        _ => break,
                    }
                }
                out.push(Read {
                    root: name,
                    path,
                    counted: counted(bytes, start, i),
                    span: start..i,
                });
                out.append(&mut within);
                after_dot = false;
            }
            _ => {
                after_dot = false;
                i += 1;
            }
        }
    }
    out
}

/// The index just past the quoted text that starts at `i`.
pub fn skip_quoted(bytes: &[u8], mut i: usize) -> usize {
    let b = bytes[i];
    let triple = bytes.get(i..i + 3) == Some(&[b, b, b][..]);
    let close: &[u8] = if triple { &[b, b, b] } else { &[b] };
    i += close.len();
    while i < bytes.len() && !bytes[i..].starts_with(close) {
        i += if bytes[i] == b'\\' { 2 } else { 1 };
    }
    i + close.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_past_keys_go_on_past_a_computed_key_and_say_what_only_counts() {
        let read = |root: &str, path: &[Option<&str>], counted: bool| {
            (
                root.to_owned(),
                path.iter()
                    .map(|p| p.map(str::to_owned))
                    .collect::<Vec<_>>(),
                counted,
            )
        };
        let found = |expr: &str| {
            reads_past_keys(expr)
                .into_iter()
                .map(|r| (r.root.to_owned(), r.path, r.counted))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            found("deps.topics[params.topic].outputs['pass' + 'word'] + x.y[\"a\\u0061\"]"),
            [
                read(
                    "deps",
                    &[Some("topics"), None, Some("outputs"), None],
                    false
                ),
                read("params", &[Some("topic")], false),
                read("x", &[Some("y"), None], false),
            ]
        );
        assert_eq!(
            found("size(a.b) + b.c.size() + int(has(c.d)) + size(e[f(g)])"),
            [
                read("a", &[Some("b")], true),
                read("b", &[Some("c")], true),
                read("c", &[Some("d")], true),
                read("e", &[None], true),
                read("g", &[], false),
            ]
        );
        assert_eq!(
            found("a.map(k, k) + b.map(k, k != '', k) + c.all(k, v, v) + d.transformList(i, v, v)"),
            [
                read("a", &[], true),
                read("k", &[], false),
                read("k", &[], false),
                read("b", &[], true),
                read("k", &[], false),
                read("k", &[], false),
                read("k", &[], false),
                read("c", &[], false),
                read("k", &[], false),
                read("v", &[], false),
                read("v", &[], false),
                read("d", &[], false),
                read("i", &[], false),
                read("v", &[], false),
                read("v", &[], false),
            ]
        );
        assert_eq!(
            found("x.size(a) + size(b, c) + size(d) + e"),
            [
                read("x", &[], false),
                read("a", &[], false),
                read("b", &[], false),
                read("c", &[], false),
                read("d", &[], true),
                read("e", &[], false),
            ]
        );
        // Unlike reads, which stop at the computed key.
        assert_eq!(
            reads("deps.topics[params.topic].outputs.password"),
            [
                ("deps", vec!["topics".to_owned()]),
                ("params", vec!["topic".to_owned()])
            ]
        );
    }

    #[test]
    fn reads_follow_fields_and_quoted_keys_from_a_root() {
        assert_eq!(
            reads("db.spec['password'] + string(x) + y.data[\"a.b\"].c"),
            [
                ("db", vec!["spec".to_owned(), "password".to_owned()]),
                ("x", vec![]),
                (
                    "y",
                    vec!["data".to_owned(), "a.b".to_owned(), "c".to_owned()]
                ),
            ]
        );
        assert_eq!(
            reads("'db.spec' + size(z.items)"),
            [("z", vec!["items".to_owned()])]
        );
        // Optional fields and keys are fields and keys.
        assert_eq!(
            reads("db.?spec[?'password'].orValue('')"),
            [("db", vec!["spec".to_owned(), "password".to_owned()])]
        );
        assert_eq!(
            reads("db.status.exists(c, c)"),
            [
                ("db", vec!["status".to_owned()]),
                ("c", vec![]),
                ("c", vec![])
            ]
        );
    }
}
