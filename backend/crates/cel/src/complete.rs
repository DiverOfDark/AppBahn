//! Help for a person writing text with expressions (`crate::expansion`):
//! what its parts are, to colour them, and what may come next where they
//! type.

use std::ops::Range;

use crate::env::Callable;
use crate::expansion::{CLOSE, ENV, OPEN, Piece, ROOT, Resources, pieces};
use crate::functions::help;
use crate::reads::{ident, is_ident, skip_quoted, walk};

/// A part of a text to show in a style of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// What it is.
    pub kind: MarkKind,
    /// The bytes it takes.
    pub span: Range<usize>,
}

/// What a part of a text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    /// An expression's `${{` or `}}`, or the `$${{` that writes one.
    Bracket,
    /// A name it reads, or a field of it.
    Name,
    /// A function or method it calls.
    Function,
    /// Quoted text.
    Text,
    /// A number, `true`, `false` or `null`.
    Constant,
}

/// What may come next at a place in a text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Suggestions {
    /// What a person typed of it so far, which narrows them, in bytes.
    pub typed: Range<usize>,
    /// Whether they show as the person types, not only when asked for.
    pub eager: bool,
    /// Each of them.
    pub options: Vec<Suggestion>,
}

/// One thing that may come next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// What it is.
    pub kind: SuggestionKind,
    /// How it shows, and what the text typed is matched with.
    pub label: String,
    /// What goes in place of `span`.
    pub insert: String,
    /// The bytes it replaces.
    pub span: Range<usize>,
    /// Where in `insert` the cursor goes, in bytes.
    pub cursor: usize,
    /// For a function: its arguments and result.
    pub signature: String,
    /// For a function: what it does.
    pub help: &'static str,
}

/// What a suggestion is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SuggestionKind {
    /// The variable that holds the outputs, `deps`.
    Root,
    /// A resource the instance uses.
    Resource(String),
    /// An output of one.
    Output {
        /// The resource.
        resource: String,
        /// The output's key.
        key: String,
    },
    /// A function, a method or a macro.
    Function,
}

/// Macros called by name, with their arguments.
const MACROS: &[(&str, &str)] = &[
    ("cel.bind", "(name, value, expression)"),
    ("has", "(field) → bool"),
];

/// Macros called on a list or a map, with their arguments.
const ITEM_MACROS: &[(&str, &str)] = &[
    ("all", "(item, condition) → bool"),
    ("exists", "(item, condition) → bool"),
    ("exists_one", "(item, condition) → bool"),
    ("filter", "(item, condition) → list"),
    ("map", "(item, expression) → list"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lexeme {
    Name,
    Number,
    /// Quoted text, and whether its quote is closed.
    Text(bool),
    Symbol(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Token {
    lexeme: Lexeme,
    span: Range<usize>,
}

/// The tokens of an expression, also of one half written: quoted text with
/// no closing quote goes on to the end.
fn tokens(expr: &str) -> Vec<Token> {
    let bytes = expr.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let start = i;
        let lexeme = match b {
            b'\'' | b'"' => {
                i = skip_quoted(bytes, i);
                let closed = i <= bytes.len();
                i = i.min(bytes.len());
                Lexeme::Text(closed)
            }
            b'0'..=b'9' => {
                while bytes.get(i).is_some_and(|&b| is_ident(b) || b == b'.') {
                    i += 1;
                }
                Lexeme::Number
            }
            b if is_ident(b) => {
                i = ident(bytes, i);
                Lexeme::Name
            }
            b if b.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            b => {
                i += 1;
                Lexeme::Symbol(b)
            }
        };
        out.push(Token {
            lexeme,
            span: start..i,
        });
    }
    out
}

/// The parts of `text` to show in styles of their own, in order.
pub fn marks(text: &str) -> Vec<Mark> {
    let mut out = Vec::new();
    for piece in pieces(text) {
        let (whole, body, closed) = match piece {
            Piece::Plain(_) => continue,
            Piece::Escaped(span) => {
                out.push(Mark {
                    kind: MarkKind::Bracket,
                    span,
                });
                continue;
            }
            Piece::Expression {
                whole,
                body,
                closed,
            } => (whole, body, closed),
        };
        out.push(Mark {
            kind: MarkKind::Bracket,
            span: whole.start..body.start,
        });
        let expr = &text[body.clone()];
        let tokens = tokens(expr);
        for (i, token) in tokens.iter().enumerate() {
            let next = tokens.get(i + 1).map(|t| t.lexeme);
            let kind = match token.lexeme {
                Lexeme::Name if next == Some(Lexeme::Symbol(b'(')) => MarkKind::Function,
                Lexeme::Name => match &expr[token.span.clone()] {
                    "true" | "false" | "null" => MarkKind::Constant,
                    _ => MarkKind::Name,
                },
                Lexeme::Number => MarkKind::Constant,
                Lexeme::Text(_) => MarkKind::Text,
                Lexeme::Symbol(_) => continue,
            };
            out.push(Mark {
                kind,
                span: body.start + token.span.start..body.start + token.span.end,
            });
        }
        if closed {
            out.push(Mark {
                kind: MarkKind::Bracket,
                span: body.end..whole.end,
            });
        }
    }
    out
}

/// What may come next at the byte `cursor` of `text`, over the outputs of
/// `resources`: in an expression, the resources, their outputs and the
/// functions that fit there; outside one, a whole expression per output.
pub fn suggest(text: &str, cursor: usize, resources: &Resources) -> Suggestions {
    if !text.is_char_boundary(cursor) {
        return Suggestions::default();
    }
    for piece in pieces(text) {
        match piece {
            Piece::Expression { body, closed, .. }
                if cursor >= body.start && (cursor <= body.end || !closed) =>
            {
                let place = Place {
                    text,
                    body: body.start,
                    cursor,
                    resources,
                };
                return place.suggest().unwrap_or_default();
            }
            // In a bracket of an expression, or in an escape.
            Piece::Expression { whole, .. } | Piece::Escaped(whole)
                if cursor > whole.start && cursor < whole.end =>
            {
                return Suggestions::default();
            }
            _ => {}
        }
    }
    outside(text, cursor, resources)
}

/// What stands at a place in an expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meaning {
    /// What it is.
    pub kind: SuggestionKind,
    /// The bytes it takes.
    pub span: Range<usize>,
    /// For a function: its name, its arguments and result.
    pub signature: String,
    /// For a function: what it does.
    pub help: &'static str,
}

/// What stands at the byte `at` of `text`: the output or the resource an
/// expression reads there, or the function it calls; `None` for anything
/// else, and for a function the value before it does not have.
pub fn meaning(text: &str, at: usize) -> Option<Meaning> {
    let body = pieces(text).into_iter().find_map(|piece| match piece {
        Piece::Expression { body, .. } if body.contains(&at) => Some(body),
        _ => None,
    })?;
    let expr = &text[body.clone()];
    let at = at - body.start;
    let here = |span: &Range<usize>| body.start + span.start..body.start + span.end;
    if let Some(read) = walk(expr, false)
        .into_iter()
        .find(|r| r.root == ROOT && r.span.contains(&at))
    {
        let span = here(&read.span);
        let mut path = read.path.into_iter().flatten();
        let kind = match (path.next(), path.next()) {
            (None, _) => SuggestionKind::Root,
            (Some(resource), None) => SuggestionKind::Resource(resource),
            (Some(resource), Some(key)) => SuggestionKind::Output { resource, key },
        };
        return Some(Meaning {
            kind,
            span,
            signature: String::new(),
            help: "",
        });
    }
    let tokens = tokens(expr);
    let i = tokens
        .iter()
        .position(|t| t.lexeme == Lexeme::Name && t.span.contains(&at))?;
    if symbol(&tokens, Some(i + 1)) != Some(b'(') {
        return None;
    }
    let name = &expr[tokens[i].span.clone()];
    let mut found = functions().into_iter().find(|f| f.name == name);
    let mut start = tokens[i].span.start;
    if let Some(dot) = i.checked_sub(1)
        && symbol(&tokens, Some(dot)) == Some(b'.')
    {
        let receiver = receiver(expr, &tokens[..dot])?;
        let dotted = &expr[receiver.start..tokens[i].span.end];
        found = functions().into_iter().find(|f| f.name == dotted);
        if found.is_some() {
            start = receiver.start;
        } else {
            let (mut methods, items) = ENV.as_ref()?.methods(&expr[receiver])?;
            if items {
                methods.extend(macros(ITEM_MACROS));
            }
            found = methods.into_iter().find(|m| m.name == name);
        }
    }
    let found = found?;
    Some(Meaning {
        kind: SuggestionKind::Function,
        span: here(&(start..tokens[i].span.end)),
        help: help(&found.name).unwrap_or_default(),
        signature: found.name + &found.signature,
    })
}

/// A whole expression per output, where a text has none yet; as the person
/// types, once they type the `$` one starts with.
fn outside(text: &str, cursor: usize, resources: &Resources) -> Suggestions {
    let before = &text[..cursor];
    let typed = ["${", "$"]
        .into_iter()
        .find(|start| before.ends_with(start))
        .map_or(0, str::len);
    let from = cursor - typed;
    // A second `$` would write the expression as text.
    if before[..from].ends_with('$') {
        return Suggestions::default();
    }
    let span = from..cursor;
    let options = outputs(resources)
        .map(|(resource, key)| {
            let insert = format!("{OPEN} {ROOT}{}{} {CLOSE}", select(resource), select(key));
            Suggestion::plain(
                SuggestionKind::Output {
                    resource: resource.clone(),
                    key: key.clone(),
                },
                insert.clone(),
                insert,
                span.clone(),
            )
        })
        .collect();
    Suggestions {
        eager: typed > 0,
        typed: span,
        options,
    }
}

/// Each output of each resource whose outputs are known.
fn outputs(resources: &Resources) -> impl Iterator<Item = (&String, &String)> {
    resources
        .iter()
        .flat_map(|(name, keys)| keys.iter().flatten().map(move |key| (name, key)))
}

/// How an expression selects `key`: `.key`, or `['ca.crt']` for one that is
/// not a name it can select with a dot.
fn select(key: &str) -> String {
    let dotted = !key.is_empty()
        && !key.starts_with(|c: char| c.is_ascii_digit())
        && key.bytes().all(is_ident)
        && cel_core::parse(&format!("x.{key}")).is_ok();
    if dotted {
        format!(".{key}")
    } else {
        format!("['{}']", quoted(key, '\''))
    }
}

/// `key` as quoted text holds it.
fn quoted(key: &str, quote: char) -> String {
    key.replace('\\', "\\\\")
        .replace(quote, &format!("\\{quote}"))
}

impl Suggestion {
    fn plain(
        kind: SuggestionKind,
        label: String,
        insert: String,
        span: Range<usize>,
    ) -> Suggestion {
        Suggestion {
            kind,
            label,
            cursor: insert.len(),
            insert,
            span,
            signature: String::new(),
            help: "",
        }
    }

    /// A call of `callable`, with the cursor where its arguments go;
    /// `called` when its `(` is there already.
    fn call(callable: Callable, span: Range<usize>, called: bool) -> Suggestion {
        let Callable {
            name,
            signature,
            takes,
        } = callable;
        let insert = if called {
            name.clone()
        } else {
            format!("{name}()")
        };
        Suggestion {
            kind: SuggestionKind::Function,
            cursor: insert.len() - usize::from(!called && takes),
            insert,
            span,
            signature,
            help: help(&name).unwrap_or_default(),
            label: name,
        }
    }
}

/// A place in an expression where a person types.
struct Place<'a> {
    text: &'a str,
    /// Where the expression starts in the text.
    body: usize,
    /// Where the person types, in the text.
    cursor: usize,
    resources: &'a Resources,
}

impl Place<'_> {
    fn suggest(&self) -> Option<Suggestions> {
        let before = &self.text[self.body..self.cursor];
        let tokens = tokens(before);
        if let Some((last, rest)) = tokens.split_last()
            && last.lexeme == Lexeme::Text(false)
        {
            return self.key(before, rest, last.span.start);
        }
        // The name the person is in, up to where it ends past the cursor.
        let (start, rest) = match tokens.split_last() {
            Some((last, rest)) if last.span.end == before.len() => match last.lexeme {
                Lexeme::Name => (last.span.start, rest),
                Lexeme::Number => return None,
                _ => (before.len(), &tokens[..]),
            },
            _ => (before.len(), &tokens[..]),
        };
        let typed = self.body + start..self.cursor;
        let span = typed.start..ident(self.text.as_bytes(), self.cursor);
        let called = self.text[span.end..].starts_with('(');
        let eager = !typed.is_empty();
        let (options, eager) = match rest.last().map(|t| t.lexeme) {
            Some(Lexeme::Symbol(b'.')) => (
                self.members(before, rest, rest.len() - 1, span, called)?,
                true,
            ),
            Some(Lexeme::Symbol(b'?')) if symbol(rest, rest.len().checked_sub(2)) == Some(b'.') => {
                (
                    self.members(before, rest, rest.len() - 2, span, called)?,
                    true,
                )
            }
            // A value stands there already: an operator comes next.
            Some(Lexeme::Number | Lexeme::Text(_) | Lexeme::Symbol(b')' | b']' | b'}')) => {
                return None;
            }
            Some(Lexeme::Name) if !is_operator(before, rest.last()?) => return None,
            None => (self.values(&span, called), true),
            _ => (self.values(&span, called), eager),
        };
        Some(Suggestions {
            typed,
            eager,
            options,
        })
    }

    /// What a value may start with: the outputs, `deps`, and the functions.
    fn values(&self, span: &Range<usize>, called: bool) -> Vec<Suggestion> {
        let mut out: Vec<_> = outputs(self.resources)
            .map(|(resource, key)| {
                let path = format!("{ROOT}{}{}", select(resource), select(key));
                Suggestion::plain(
                    SuggestionKind::Output {
                        resource: resource.clone(),
                        key: key.clone(),
                    },
                    path.clone(),
                    path,
                    span.clone(),
                )
            })
            .collect();
        out.push(Suggestion::plain(
            SuggestionKind::Root,
            ROOT.to_owned(),
            ROOT.to_owned(),
            span.clone(),
        ));
        out.extend(calls(functions(), span, called));
        out
    }

    /// What may follow the dot at `dot` among `tokens`: the resources after
    /// `deps`, the outputs after one, and otherwise the methods of the value
    /// before it.
    fn members(
        &self,
        before: &str,
        tokens: &[Token],
        dot: usize,
        span: Range<usize>,
        called: bool,
    ) -> Option<Vec<Suggestion>> {
        let receiver = receiver(before, &tokens[..dot])?;
        let dot = tokens[dot].span.start;
        let optional = before[dot..].starts_with(".?");
        if let Some(keys) = self.keys(&before[receiver.clone()]) {
            return Some(
                keys.into_iter()
                    .map(|(kind, key)| {
                        let selected = select(&key);
                        // A key in brackets takes the place of the dot too.
                        match selected.strip_prefix('.') {
                            Some(name) => {
                                let name = name.to_owned();
                                Suggestion::plain(kind, key, name, span.clone())
                            }
                            None => {
                                let insert = match selected.strip_prefix('[') {
                                    Some(rest) if optional => format!("[?{rest}"),
                                    _ => selected,
                                };
                                let span = self.body + dot..span.end;
                                Suggestion::plain(kind, key, insert, span)
                            }
                        }
                    })
                    .collect(),
            );
        }
        // A function whose name has a dot, such as `sets.contains`.
        let prefix = format!("{}.", &before[receiver.clone()]);
        let dotted: Vec<_> = functions()
            .into_iter()
            .filter(|f| f.name.starts_with(&prefix))
            .collect();
        if !dotted.is_empty() {
            let mut options = calls(dotted, &span, called);
            for o in &mut options {
                o.insert.drain(..prefix.len());
                o.cursor -= prefix.len();
                o.label.drain(..prefix.len());
            }
            return Some(options);
        }
        let (mut methods, items) = ENV.as_ref()?.methods(&before[receiver])?;
        if items {
            methods.extend(macros(ITEM_MACROS));
        }
        Some(calls(methods, &span, called))
    }

    /// The keys that may go in the quoted text open at `quote`, after the
    /// `[` that selects one.
    fn key(&self, before: &str, tokens: &[Token], quote: usize) -> Option<Suggestions> {
        let mut open = tokens.len().checked_sub(1)?;
        if symbol(tokens, Some(open)) == Some(b'?') {
            open = open.checked_sub(1)?;
        }
        if symbol(tokens, Some(open)) != Some(b'[') {
            return None;
        }
        let receiver = receiver(before, &tokens[..open])?;
        let mark = before[quote..].chars().next()?;
        let typed = self.body + quote + 1..self.cursor;
        // Past the cursor: the rest of the key, when its quote is closed.
        let after = &self.text[self.cursor..];
        let rest = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)))
            .unwrap_or(after.len());
        let closed = after[rest..].starts_with(mark);
        let span = typed.start..self.cursor + if closed { rest } else { 0 };
        let options = self
            .keys(&before[receiver])?
            .into_iter()
            .map(|(kind, key)| {
                let mut insert = quoted(&key, mark);
                if !closed {
                    insert.push(mark);
                    insert.push(']');
                }
                Suggestion::plain(kind, key, insert, span.clone())
            })
            .collect();
        Some(Suggestions {
            typed,
            eager: true,
            options,
        })
    }

    /// The keys of `expr` when it is `deps`, the resources, or one of them,
    /// its outputs.
    fn keys(&self, expr: &str) -> Option<Vec<(SuggestionKind, String)>> {
        let reads = walk(expr, false);
        let [read] = reads.as_slice() else {
            return None;
        };
        if read.root != ROOT || read.span != (0..expr.len()) {
            return None;
        }
        match read.path.as_slice() {
            [] => Some(
                self.resources
                    .keys()
                    .map(|name| (SuggestionKind::Resource(name.clone()), name.clone()))
                    .collect(),
            ),
            [Some(resource)] => Some(
                self.resources
                    .get(resource)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|key| {
                        let kind = SuggestionKind::Output {
                            resource: resource.clone(),
                            key: key.clone(),
                        };
                        (kind, key.clone())
                    })
                    .collect(),
            ),
            _ => None,
        }
    }
}

/// The functions and macros an expression calls by name.
fn functions() -> Vec<Callable> {
    let mut all = ENV.as_ref().map(|e| e.functions()).unwrap_or_default();
    all.extend(macros(MACROS));
    all
}

fn macros(of: &[(&str, &str)]) -> Vec<Callable> {
    of.iter()
        .map(|(name, signature)| Callable {
            name: (*name).to_owned(),
            signature: (*signature).to_owned(),
            takes: true,
        })
        .collect()
}

fn calls(mut callables: Vec<Callable>, span: &Range<usize>, called: bool) -> Vec<Suggestion> {
    callables.sort_by(|a, b| a.name.cmp(&b.name));
    callables
        .into_iter()
        .map(|c| Suggestion::call(c, span.clone(), called))
        .collect()
}

/// Whether a name is the operator `in`, after which a value comes.
fn is_operator(expr: &str, token: &Token) -> bool {
    &expr[token.span.clone()] == "in"
}

fn symbol(tokens: &[Token], at: Option<usize>) -> Option<u8> {
    match tokens.get(at?)?.lexeme {
        Lexeme::Symbol(b) => Some(b),
        _ => None,
    }
}

/// The value `tokens` end with, which a dot or a `[` after them selects
/// from: `deps.db` of `'x' + deps.db`, and `f(a).b[0]` of `(f(a).b[0]`.
fn receiver(expr: &str, tokens: &[Token]) -> Option<Range<usize>> {
    let end = tokens.last()?.span.end;
    let mut i = tokens.len();
    loop {
        i = i.checked_sub(1)?;
        if let Lexeme::Symbol(close) = tokens[i].lexeme {
            if !matches!(close, b')' | b']' | b'}') {
                return None;
            }
            i = opening(tokens, i)?;
            let before = i.checked_sub(1).map(|b| &tokens[b]);
            match (close, before.map(|t| t.lexeme)) {
                // What a `[` selects from, or else a list.
                (
                    b']',
                    Some(Lexeme::Name | Lexeme::Text(_) | Lexeme::Symbol(b')' | b']' | b'}')),
                ) if before.is_some_and(|t| !is_operator(expr, t)) => continue,
                // The name of what is called, or else a group.
                (b')', Some(Lexeme::Name)) if before.is_some_and(|t| !is_operator(expr, t)) => {
                    i -= 1;
                }
                _ => {}
            }
        }
        let mut dot = i.checked_sub(1);
        if symbol(tokens, dot) == Some(b'?') && symbol(tokens, i.checked_sub(2)) == Some(b'.') {
            dot = i.checked_sub(2);
        }
        match dot {
            Some(d) if symbol(tokens, dot) == Some(b'.') => i = d,
            _ => return Some(tokens[i].span.start..end),
        }
    }
}

/// The index of the token that opens the bracket the one at `close` closes.
fn opening(tokens: &[Token], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for i in (0..=close).rev() {
        match symbol(tokens, Some(i)) {
            Some(b')' | b']' | b'}') => depth += 1,
            Some(b'(' | b'[' | b'{') => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn resources() -> Resources {
        let keys = |keys: &[&str]| Some(keys.iter().map(|&k| k.to_owned()).collect());
        BTreeMap::from([
            ("db".to_owned(), keys(&["host", "uri", "ca.crt"])),
            ("my-cache".to_owned(), None),
        ])
    }

    /// What is suggested where `|` stands in `text`.
    fn at(text: &str) -> Suggestions {
        let cursor = text.find('|').expect("a cursor");
        suggest(&text.replacen('|', "", 1), cursor, &resources())
    }

    fn labels(text: &str) -> Vec<String> {
        at(text).options.into_iter().map(|o| o.label).collect()
    }

    /// `text` once the suggestion `label` is picked, `|` where the cursor
    /// goes.
    fn picked(text: &str, label: &str) -> String {
        let found = at(text)
            .options
            .into_iter()
            .find(|o| o.label == label)
            .unwrap_or_else(|| panic!("{label} at {text}: {:?}", labels(text)));
        let mut out = text.replacen('|', "", 1);
        let mut insert = found.insert;
        insert.insert(found.cursor, '|');
        out.replace_range(found.span, &insert);
        out
    }

    #[test]
    fn after_deps_come_the_resources_and_after_one_its_outputs() {
        for text in [
            "${{ deps.|",
            "${{ deps.d| }}",
            "${{ 'x' + string(deps.|) }}",
            "${{ deps['|",
            "é ${{ deps.? | }}",
        ] {
            assert_eq!(labels(text), ["db", "my-cache"], "{text}");
        }
        for text in [
            "${{ deps.db.|",
            "${{ deps.db.h|ost }}",
            "${{ deps['db'].| }}",
            "${{ deps.db[\"| }}",
            "${{ deps.db['ho|st'] }}",
            "${{ [1].size() == 1 ? deps.db.| : '' }}",
        ] {
            assert_eq!(labels(text), ["ca.crt", "host", "uri"], "{text}");
        }
        assert!(labels("${{ deps['my-cache'].| }}").is_empty());
        assert!(labels("${{ deps.nope.| }}").is_empty());
    }

    #[test]
    fn picking_one_writes_it_as_the_expression_must_select_it() {
        for (text, label, expected) in [
            ("${{ deps.d| }}", "db", "${{ deps.db| }}"),
            ("${{ deps.| }}", "my-cache", "${{ deps['my-cache']| }}"),
            ("${{ deps.?my| }}", "my-cache", "${{ deps[?'my-cache']| }}"),
            ("${{ deps.db.h|xx }}", "host", "${{ deps.db.host| }}"),
            ("${{ deps.db.c| }}", "ca.crt", "${{ deps.db['ca.crt']| }}"),
            ("${{ deps.db['| }}", "ca.crt", "${{ deps.db['ca.crt']| }}"),
            (
                "${{ deps.db[\"c|\"] }}",
                "ca.crt",
                "${{ deps.db[\"ca.crt|\"] }}",
            ),
            (
                "${{ deps.db.uri.sp| }}",
                "split",
                "${{ deps.db.uri.split(|) }}",
            ),
            (
                "${{ deps.db.uri.tr| }}",
                "trim",
                "${{ deps.db.uri.trim()| }}",
            ),
            (
                "${{ deps.db.uri.sp|(',') }}",
                "split",
                "${{ deps.db.uri.split|(',') }}",
            ),
            ("${{ ur|", "url", "${{ url(|)"),
            ("${{ sets.c|", "contains", "${{ sets.contains(|)"),
            ("${{ | }}", "deps.db['ca.crt']", "${{ deps.db['ca.crt']| }}"),
            ("a $|b", "${{ deps.db.host }}", "a ${{ deps.db.host }}|b"),
            ("a ${|", "${{ deps.db.uri }}", "a ${{ deps.db.uri }}|"),
        ] {
            assert_eq!(picked(text, label), expected, "{text}");
        }
    }

    #[test]
    fn after_a_value_come_the_functions_of_its_type() {
        let text = labels("${{ deps.db.uri.| }}");
        assert!(text.contains(&"startsWith".to_owned()), "{text:?}");
        assert!(!text.contains(&"getHost".to_owned()), "{text:?}");
        assert!(!text.contains(&"map".to_owned()), "{text:?}");
        let url = labels("${{ url(deps.db.uri).| }}");
        assert!(url.contains(&"getHost".to_owned()), "{url:?}");
        assert!(!url.contains(&"startsWith".to_owned()), "{url:?}");
        let list = labels("${{ deps.db.uri.split(',')[0].split(':').j| }}");
        assert!(list.contains(&"join".to_owned()), "{list:?}");
        assert!(list.contains(&"map".to_owned()), "{list:?}");
        let host = at("${{ url(deps.db.uri).getHostn| }}")
            .options
            .into_iter()
            .find(|o| o.label == "getHostname")
            .expect("getHostname");
        assert_eq!(host.signature, "() → string");
        assert!(!host.help.is_empty());
    }

    #[test]
    fn a_value_starts_with_an_output_or_a_function_and_nothing_follows_one_unasked() {
        let start = labels("${{ | }}");
        assert_eq!(
            start[..4],
            ["deps.db['ca.crt']", "deps.db.host", "deps.db.uri", "deps"]
        );
        for name in ["has", "string", "url"] {
            assert!(start.contains(&name.to_owned()), "{start:?}");
        }
        assert!(start.iter().all(|l| !l.starts_with(['_', '@', '!'])));
        for text in [
            "${{ deps.db.uri | }}",
            "${{ deps.db.uri d| }}",
            "${{ 1| }}",
            "${{ 'a|' }}",
            "${{ x['a'].| }}",
            "$$|",
            "$|${{ deps.db.uri }}",
            "$${{ deps.| }}",
        ] {
            let found = at(text);
            assert!(
                found.options.is_empty() || !found.eager,
                "{text}: {found:?}"
            );
        }
    }

    #[test]
    fn they_show_as_the_person_types_only_where_one_is_started() {
        for text in ["${{|", "${{ |", "$|", "a${|", "${{ deps.|", "${{ s|"] {
            assert!(at(text).eager, "{text}");
        }
        for text in ["|", "postgres://|", "${{ deps.db.uri + | }}"] {
            let found = at(text);
            assert!(!found.eager && !found.options.is_empty(), "{text}");
        }
    }

    #[test]
    fn any_place_in_any_text_is_answered() {
        for text in [
            "é ${{ deps.db['é'].x(1, [2]) }} $${{ '",
            "${{ )]}.?.[ \"\\",
            "${{ in (deps).a in [deps]. }}",
            "${{ '''a' }} b''' }}",
        ] {
            marks(text);
            for cursor in 0..=text.len() + 1 {
                suggest(text, cursor, &resources());
                if let Some(start) = text.get(..cursor) {
                    marks(start);
                    suggest(start, start.len(), &resources());
                }
            }
        }
    }

    #[test]
    fn the_parts_of_an_expression_are_told_apart() {
        let text = "a ${{ f(deps.db, 'x', 1.5, true) }} $${{ b";
        let found: Vec<_> = marks(text)
            .into_iter()
            .map(|m| (m.kind, &text[m.span]))
            .collect();
        assert_eq!(
            found,
            [
                (MarkKind::Bracket, "${{"),
                (MarkKind::Function, "f"),
                (MarkKind::Name, "deps"),
                (MarkKind::Name, "db"),
                (MarkKind::Text, "'x'"),
                (MarkKind::Constant, "1.5"),
                (MarkKind::Constant, "true"),
                (MarkKind::Bracket, "}}"),
                (MarkKind::Bracket, "$${{"),
            ]
        );
    }

    #[test]
    fn a_name_in_an_expression_is_what_it_reads_or_calls() {
        let at = |text: &str| {
            let cursor = text.find('|').expect("a cursor");
            let text = text.replacen('|', "", 1);
            meaning(&text, cursor).map(|m| (m.kind, text[m.span].to_owned(), m.signature))
        };
        let output = SuggestionKind::Output {
            resource: "db".to_owned(),
            key: "ca.crt".to_owned(),
        };
        assert_eq!(
            at("é ${{ deps.d|b['ca.crt'].size() }}"),
            Some((output, "deps.db['ca.crt']".to_owned(), String::new()))
        );
        assert_eq!(
            at("${{ |deps.db }}").map(|m| m.0),
            Some(SuggestionKind::Resource("db".to_owned()))
        );
        let called = |text: &str| at(text).map(|(_, span, signature)| (span, signature));
        for (text, span, signature) in [
            (
                "${{ u|rl(deps.db.uri).getPort() }}",
                "url",
                "url(string) → kubernetes.URL",
            ),
            (
                "${{ url(deps.db.uri).get|Port() }}",
                "getPort",
                "getPort() → string",
            ),
            (
                "${{ ['a'].m|ap(x, x) }}",
                "map",
                "map(item, expression) → list",
            ),
        ] {
            assert_eq!(
                called(text),
                Some((span.to_owned(), signature.to_owned())),
                "{text}"
            );
        }
        assert_eq!(
            called("${{ sets.cont|ains([1], [1]) }}").map(|(span, _)| span),
            Some("sets.contains".to_owned())
        );
        for text in [
            "p|lain",
            "${{ 'a|' }}",
            "${{ no|pe(1) }}",
            "${{ 'a'.no|pe() }}",
            "${{ |",
        ] {
            assert_eq!(at(text), None, "{text}");
        }
    }
}
