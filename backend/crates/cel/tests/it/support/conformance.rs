//! cel-spec's `simple` conformance tests, read from their text files into
//! cases the engine runs, or skipped with the reason.

use std::collections::BTreeMap;

use appbahn_cel::{Bindings, Duration, Env, Key, Timestamp, Type, Value};

use super::textproto::{self, Field, Message};

/// One test of a file, ready to run or skipped.
pub struct Test {
    pub file: String,
    pub section: String,
    pub name: String,
    pub run: Result<Run, String>,
}

pub struct Run {
    pub expr: String,
    pub vars: Vec<(String, Type)>,
    pub bindings: Bindings,
    pub check: bool,
    pub expect: Expect,
}

pub enum Expect {
    /// Evaluates to this value; with a type, also checks to it.
    Value(Value, Option<String>),
    /// Only checks, to this type.
    Type(String),
    /// Fails to evaluate (or to check).
    Error,
}

pub enum Outcome {
    Pass,
    Fail(String),
    Skip(String),
}

/// Reads a `simple` test file.
pub fn read(file: &str, text: &str) -> Result<Vec<Test>, String> {
    let root = textproto::parse(text).map_err(|e| format!("{file}: {e}"))?;
    let mut tests = Vec::new();
    for section in root.messages("section") {
        let section_name = section.string("name").unwrap_or_default();
        for t in section.messages("test") {
            tests.push(Test {
                file: file.to_string(),
                section: section_name.clone(),
                name: t.string("name").unwrap_or_default(),
                run: run(t),
            });
        }
    }
    Ok(tests)
}

fn run(t: &Message) -> Result<Run, String> {
    if t.get("container").is_some() {
        return Err("names a container, which only protobuf names use".into());
    }
    if t.flag("disable_macros") {
        return Err("runs without macros, which templates always have".into());
    }
    if t.get("unknown").is_some() || t.get("any_unknowns").is_some() {
        return Err("expects unknowns from partial evaluation, which rendering never does".into());
    }
    let expr = t.string("expr").ok_or("no expr")?;
    if constructs_message(&expr) {
        return Err("constructs a protobuf message, which templates never do".into());
    }
    if expr.contains("google.protobuf.") {
        return Err("names a protobuf type, which templates never do".into());
    }
    let mut vars: Vec<(String, Type)> = Vec::new();
    for decl in t.messages("type_env") {
        let name = decl.string("name").ok_or("a declaration with no name")?;
        let Some(ident) = decl.message("ident") else {
            return Err("declares a function, which templates cannot".into());
        };
        let ty = type_of(ident.message("type").ok_or("an ident with no type")?)?;
        vars.push((name, ty));
    }
    let mut bindings = Bindings::new();
    for b in t.messages("bindings") {
        let name = b.string("key").ok_or("a binding with no key")?;
        let v = b
            .message("value")
            .and_then(|v| v.message("value"))
            .ok_or("a binding with no value")?;
        let value = value_of(v)?;
        if !vars.iter().any(|(n, _)| *n == name) {
            vars.push((name.clone(), Type::Dyn));
        }
        bindings.insert(name, value);
    }
    let expect = if let Some(v) = t.message("value") {
        Expect::Value(value_of(v)?, None)
    } else if let Some(typed) = t.message("typed_result") {
        let ty = typed.message("deduced_type").map(type_name).transpose()?;
        match (typed.message("result"), ty) {
            (Some(v), ty) => Expect::Value(value_of(v)?, ty),
            (None, Some(ty)) => Expect::Type(ty),
            (None, None) => return Err("a typed result with nothing to compare".into()),
        }
    } else if t.get("eval_error").is_some() || t.get("any_eval_errors").is_some() {
        Expect::Error
    } else {
        Expect::Value(Value::Bool(true), None)
    };
    Ok(Run {
        expr,
        vars,
        bindings,
        check: !t.flag("disable_check"),
        expect,
    })
}

/// Whether a test skipped for this reason needs protobuf messages, names or
/// types, which templates never have. Every such reason names protobuf.
pub fn needs_protobuf(reason: &str) -> bool {
    reason.contains("protobuf")
}

/// Runs one test.
pub fn outcome(test: &Test) -> Outcome {
    let r = match &test.run {
        Err(reason) => return Outcome::Skip(reason.clone()),
        Ok(r) => r,
    };
    let env = match Env::new(r.vars.iter().cloned()) {
        Ok(env) => env,
        Err(e) => return Outcome::Fail(format!("the environment does not build: {e}")),
    };
    let program = if r.check {
        env.compile(&r.expr)
    } else {
        env.compile_unchecked(&r.expr)
    };
    let program = match (program, &r.expect) {
        (Ok(p), _) => p,
        (Err(_), Expect::Error) => return Outcome::Pass,
        (Err(e), _) => return Outcome::Fail(format!("does not compile: {e}")),
    };
    let ty = program.result_type().to_string();
    match &r.expect {
        Expect::Type(want) if ty == *want => Outcome::Pass,
        Expect::Type(want) => Outcome::Fail(format!("type {ty}, expected {want}")),
        Expect::Error => match program.eval(&r.bindings) {
            Err(_) => Outcome::Pass,
            Ok(v) => Outcome::Fail(format!("{v}, expected an error")),
        },
        Expect::Value(want, want_ty) => {
            if let Some(want_ty) = want_ty
                && ty != *want_ty
            {
                return Outcome::Fail(format!("type {ty}, expected {want_ty}"));
            }
            match program.eval(&r.bindings) {
                Ok(v) if v.to_string() == want.to_string() => Outcome::Pass,
                Ok(v) => Outcome::Fail(format!("{v}, expected {want}")),
                Err(e) => Outcome::Fail(format!("error {e}, expected {want}")),
            }
        }
    }
}

/// Whether an expression has a message literal, `Name{...}`, outside its
/// string literals.
fn constructs_message(expr: &str) -> bool {
    let mut quote: Option<char> = None;
    // The identifier just before, when nothing but space or a comment follows it.
    let mut word = String::new();
    let mut spaced = false;
    let mut chars = expr.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                word.clear();
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '{' if !word.is_empty() && word != "in" => return true,
            c if c.is_ascii_alphanumeric() || c == '_' || c == '.' => {
                if spaced && c != '.' && !word.ends_with('.') {
                    word.clear();
                }
                spaced = false;
                word.push(c);
            }
            c if c.is_whitespace() => spaced = true,
            _ => word.clear(),
        }
    }
    false
}

fn type_of(t: &Message) -> Result<Type, String> {
    Ok(if let Some(p) = t.token("primitive") {
        match p {
            "BOOL" => Type::Bool,
            "INT64" => Type::Int,
            "UINT64" => Type::Uint,
            "DOUBLE" => Type::Double,
            "STRING" => Type::String,
            "BYTES" => Type::Bytes,
            other => return Err(format!("declares a primitive {other}")),
        }
    } else if let Some(w) = t.token("well_known") {
        match w {
            "TIMESTAMP" => Type::Timestamp,
            "DURATION" => Type::Duration,
            other => {
                return Err(format!(
                    "declares the protobuf type {other}, which templates never use"
                ));
            }
        }
    } else if let Some(l) = t.message("list_type") {
        Type::List(Box::new(type_of(
            l.message("elem_type")
                .ok_or("a list with no element type")?,
        )?))
    } else if let Some(m) = t.message("map_type") {
        Type::Map(
            Box::new(type_of(
                m.message("key_type").ok_or("a map with no key type")?,
            )?),
            Box::new(type_of(
                m.message("value_type").ok_or("a map with no value type")?,
            )?),
        )
    } else if t.get("dyn").is_some() {
        Type::Dyn
    } else if t.get("null").is_some() {
        Type::Null
    } else if t.get("message_type").is_some() {
        return Err("declares a protobuf message, which templates never use".into());
    } else {
        return Err("declares a type environments have no mapping for".into());
    })
}

/// A cel-spec type, named as cel-spec names types.
fn type_name(t: &Message) -> Result<String, String> {
    Ok(if let Some(p) = t.token("primitive") {
        match p {
            "BOOL" => "bool",
            "INT64" => "int",
            "UINT64" => "uint",
            "DOUBLE" => "double",
            "STRING" => "string",
            "BYTES" => "bytes",
            other => return Err(format!("a primitive {other}")),
        }
        .into()
    } else if let Some(w) = t.token("well_known") {
        match w {
            "TIMESTAMP" => "google.protobuf.Timestamp",
            "DURATION" => "google.protobuf.Duration",
            _ => "google.protobuf.Any",
        }
        .into()
    } else if let Some(l) = t.message("list_type") {
        format!(
            "list({})",
            type_name(l.message("elem_type").ok_or("no element type")?)?
        )
    } else if let Some(m) = t.message("map_type") {
        format!(
            "map({}, {})",
            type_name(m.message("key_type").ok_or("no key type")?)?,
            type_name(m.message("value_type").ok_or("no value type")?)?
        )
    } else if t.get("dyn").is_some() {
        "dyn".into()
    } else if t.get("null").is_some() {
        "null_type".into()
    } else if let Some(inner) = t.message("type") {
        format!("type({})", type_name(inner)?)
    } else if let Some(w) = t.token("wrapper") {
        let mut inner = Message::default();
        inner
            .fields
            .push(("primitive".into(), Field::Token(w.into())));
        format!("wrapper({})", type_name(&inner)?)
    } else if let Some(a) = t.message("abstract_type") {
        let params: Vec<_> = a
            .messages("parameter_types")
            .map(type_name)
            .collect::<Result<_, _>>()?;
        format!(
            "{}({})",
            a.string("name").unwrap_or_default(),
            params.join(", ")
        )
    } else if let Some(m) = t.string("message_type") {
        m
    } else if let Some(p) = t.string("type_param") {
        return Err(format!("a type parameter {p}"));
    } else {
        return Err("a type with no name here".into());
    })
}

fn value_of(v: &Message) -> Result<Value, String> {
    let (name, field) = v.fields.first().ok_or("an empty value")?;
    let token = || match field {
        Field::Token(t) => Ok(t.as_str()),
        _ => Err(format!("{name} is not a scalar")),
    };
    let bytes = || match field {
        Field::Bytes(b) => Ok(b.clone()),
        _ => Err(format!("{name} is not a string")),
    };
    let message = || match field {
        Field::Message(m) => Ok(m),
        _ => Err(format!("{name} is not a message")),
    };
    Ok(match name.as_str() {
        "null_value" => Value::Null,
        "bool_value" => Value::Bool(token()? == "true"),
        "int64_value" => Value::Int(token()?.parse().map_err(|_| "a bad int64")?),
        "uint64_value" => Value::Uint(token()?.parse().map_err(|_| "a bad uint64")?),
        "double_value" => Value::Double(double(token()?)?),
        "string_value" => {
            Value::String(String::from_utf8(bytes()?).map_err(|_| "a string that is not UTF-8")?)
        }
        "bytes_value" => Value::Bytes(bytes()?),
        "type_value" => Value::Type(match field {
            Field::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
            Field::Token(t) => t.clone(),
            Field::Message(_) => return Err("a bad type value".into()),
        }),
        "list_value" => Value::List(
            message()?
                .messages("values")
                .map(value_of)
                .collect::<Result<_, _>>()?,
        ),
        "map_value" => Value::Map(
            message()?
                .messages("entries")
                .map(|e| {
                    let k = value_of(e.message("key").ok_or("an entry with no key")?)?;
                    let v = value_of(e.message("value").ok_or("an entry with no value")?)?;
                    Ok((key(k)?, v))
                })
                .collect::<Result<BTreeMap<_, _>, String>>()?,
        ),
        "object_value" => well_known(message()?)?,
        "enum_value" => return Err("expects a protobuf enum, which templates never use".into()),
        other => return Err(format!("a value of kind {other}")),
    })
}

/// A `google.protobuf.Any` holding a timestamp or a duration; any other
/// message skips the test.
fn well_known(any: &Message) -> Result<Value, String> {
    let (url, body) = any.fields.first().ok_or("an empty Any")?;
    let Field::Message(body) = body else {
        return Err("a bad Any".into());
    };
    let num = |name: &str| {
        body.token(name)
            .map_or(Ok(0), |t| t.parse::<i64>().map_err(|_| "a bad number"))
    };
    match url.trim_matches(['[', ']']) {
        "type.googleapis.com/google.protobuf.Timestamp" => {
            let nanos = u32::try_from(num("nanos")?).map_err(|_| "a bad timestamp")?;
            Timestamp::new(num("seconds")?, nanos)
                .map(Value::Timestamp)
                .ok_or_else(|| "a timestamp out of range".into())
        }
        "type.googleapis.com/google.protobuf.Duration" => {
            let nanos = i128::from(num("seconds")?) * 1_000_000_000 + i128::from(num("nanos")?);
            Duration::from_nanos(nanos)
                .map(Value::Duration)
                .ok_or_else(|| "a duration out of range".into())
        }
        _ => Err("expects a protobuf message, which templates never use".into()),
    }
}

fn double(t: &str) -> Result<f64, String> {
    match t.to_ascii_lowercase().as_str() {
        "inf" | "infinity" => Ok(f64::INFINITY),
        "-inf" | "-infinity" => Ok(f64::NEG_INFINITY),
        "nan" => Ok(f64::NAN),
        s => s
            .trim_end_matches('f')
            .parse()
            .map_err(|_| format!("a bad double {t}")),
    }
}

/// A map key: a bool, an int, a uint or a string.
fn key(v: Value) -> Result<Key, String> {
    Ok(match v {
        Value::Bool(b) => Key::Bool(b),
        Value::Int(i) => Key::Int(i),
        Value::Uint(u) => Key::Uint(u),
        Value::String(s) => Key::String(s),
        other => return Err(format!("a map key {other}")),
    })
}
