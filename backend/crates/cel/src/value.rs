//! CEL values: what variables are bound to, what an expression evaluates to,
//! and how both convert from and to JSON.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::sync::Arc;

use base64::Engine as _;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use serde_json::Value as Json;

use crate::error::ValueError;
use crate::types::{ObjectType, Type};

/// A CEL value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// `null`.
    Null,
    /// A `bool`.
    Bool(bool),
    /// An `int`.
    Int(i64),
    /// A `uint`.
    Uint(u64),
    /// A `double`.
    Double(f64),
    /// A `string`.
    String(String),
    /// `bytes`.
    Bytes(Vec<u8>),
    /// A list.
    List(Vec<Value>),
    /// A map, ordered by key so that equal maps are equal values.
    Map(BTreeMap<Key, Value>),
    /// A timestamp.
    Timestamp(Timestamp),
    /// A duration.
    Duration(Duration),
    /// An optional value: `optional.of(x)` or `optional.none()`.
    Optional(Option<Box<Value>>),
    /// A value of a schema object type.
    Object(ObjectValue),
    /// A value of a library's type, such as a quantity.
    Opaque(Opaque),
    /// A type value, such as the result of `type(1)`, by its name.
    Type(String),
}

/// A map key: CEL keys are booleans, integers and strings.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    /// A `bool` key.
    Bool(bool),
    /// An `int` key.
    Int(i64),
    /// A `uint` key.
    Uint(u64),
    /// A `string` key.
    String(String),
}

/// A value of a schema object type: the fields that are set.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectValue {
    ty: Arc<ObjectType>,
    fields: BTreeMap<String, Value>,
}

impl ObjectValue {
    /// An object of type `ty` with these fields set.
    pub fn new(ty: Arc<ObjectType>, fields: BTreeMap<String, Value>) -> ObjectValue {
        ObjectValue { ty, fields }
    }

    /// The object's type.
    pub fn object_type(&self) -> &Arc<ObjectType> {
        &self.ty
    }

    /// The fields that are set, by name.
    pub fn fields(&self) -> &BTreeMap<String, Value> {
        &self.fields
    }
}

/// A value of a library's type, such as `kubernetes.Quantity`, kept as the
/// string Kubernetes prints for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opaque {
    type_name: String,
    text: String,
}

impl Opaque {
    pub(crate) fn new(type_name: &str, text: String) -> Opaque {
        Opaque {
            type_name: type_name.to_owned(),
            text,
        }
    }

    /// The type's name, such as `kubernetes.Quantity`.
    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    /// The value as Kubernetes prints it, such as `1Gi` for a quantity or
    /// `10.0.0.0/8` for a CIDR; for a named format, the format's name.
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// An instant: seconds and nanoseconds since the Unix epoch, in UTC, from
/// year 1 to year 9999.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp {
    seconds: i64,
    nanos: u32,
}

/// A signed span of time, up to 10,000 years either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Duration {
    /// Nanoseconds.
    nanos: i128,
}

const NANOS: i128 = 1_000_000_000;

impl Timestamp {
    /// The instant `seconds` and `nanos` after the Unix epoch, or `None` when
    /// it is outside CEL's range or `nanos` is a second or more.
    pub fn new(seconds: i64, nanos: u32) -> Option<Timestamp> {
        let t = cel_core::Timestamp::new(seconds, i32::try_from(nanos).ok()?);
        (nanos < 1_000_000_000 && t.is_valid()).then_some(Timestamp { seconds, nanos })
    }

    /// Parses an RFC 3339 timestamp, such as `2026-12-03T10:00:00Z`, the
    /// format of a schema string with `format: date-time`.
    pub fn parse(text: &str) -> Result<Timestamp, ValueError> {
        let t = cel_core::time::parse_timestamp(text).map_err(ValueError::new)?;
        Timestamp::new(t.seconds, t.nanos as u32)
            .ok_or_else(|| ValueError::new(format!("timestamp out of range: {text}")))
    }

    pub(crate) fn to_core(self) -> cel_core::Timestamp {
        cel_core::Timestamp::new(self.seconds, self.nanos as i32)
    }
}

impl fmt::Display for Timestamp {
    /// RFC 3339 in UTC, with a fraction only when there is one, as cel-go
    /// prints timestamps: `2026-12-03T10:00:00.5Z`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&cel_core::time::format_timestamp(&self.to_core()))
    }
}

impl Duration {
    /// The longest duration either way: protobuf's 315,576,000,000 seconds
    /// and 999,999,999 nanoseconds.
    const MAX_NANOS: i128 = 315_576_000_000 * NANOS + 999_999_999;

    /// A duration of `nanos` nanoseconds, or `None` beyond the range.
    pub fn from_nanos(nanos: i128) -> Option<Duration> {
        (-Self::MAX_NANOS..=Self::MAX_NANOS)
            .contains(&nanos)
            .then_some(Duration { nanos })
    }

    /// Parses Go's duration format, such as `1h30m` or `-1.5s`, the format
    /// of a schema string with `format: duration`. Units are `ns`, `us`
    /// (or `µs`), `ms`, `s`, `m` and `h`; a fraction is exact.
    pub fn parse(text: &str) -> Result<Duration, ValueError> {
        let bad = || ValueError::new(format!("not a duration: {text:?}"));
        let (negative, mut rest) = match text.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, text.strip_prefix('+').unwrap_or(text)),
        };
        if rest == "0" {
            return Ok(Duration { nanos: 0 });
        }
        if rest.is_empty() {
            return Err(bad());
        }
        let mut total: i128 = 0;
        while !rest.is_empty() {
            let int_len = rest.bytes().take_while(u8::is_ascii_digit).count();
            let int: i128 = match &rest[..int_len] {
                "" => 0,
                digits => digits.parse().map_err(|_| bad())?,
            };
            rest = &rest[int_len..];
            let mut frac = "";
            if let Some(r) = rest.strip_prefix('.') {
                let n = r.bytes().take_while(u8::is_ascii_digit).count();
                frac = &r[..n];
                rest = &r[n..];
            }
            if int_len == 0 && frac.is_empty() {
                return Err(bad());
            }
            let unit_len = rest
                .char_indices()
                .find(|(_, c)| c.is_ascii_digit() || *c == '.')
                .map_or(rest.len(), |(i, _)| i);
            let unit: i128 = match &rest[..unit_len] {
                "ns" => 1,
                "us" | "µs" | "μs" => 1_000,
                "ms" => 1_000_000,
                "s" => NANOS,
                "m" => 60 * NANOS,
                "h" => 3600 * NANOS,
                _ => return Err(bad()),
            };
            rest = &rest[unit_len..];
            total = int
                .checked_mul(unit)
                .and_then(|t| t.checked_add(total))
                .ok_or_else(bad)?;
            let mut scale = unit;
            for digit in frac.bytes() {
                scale /= 10;
                total += i128::from(digit - b'0') * scale;
            }
        }
        Duration::from_nanos(if negative { -total } else { total }).ok_or_else(bad)
    }

    pub(crate) fn to_core(self) -> cel_core::Duration {
        cel_core::Duration::new((self.nanos / NANOS) as i64, (self.nanos % NANOS) as i32)
    }

    pub(crate) fn from_core(d: &cel_core::Duration) -> Option<Duration> {
        Duration::from_nanos(i128::from(d.seconds) * NANOS + i128::from(d.nanos))
    }
}

impl fmt::Display for Duration {
    /// Seconds with a fraction, as cel-go prints durations: `5400s`, `1.5s`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&cel_core::time::format_duration(&self.to_core()))
    }
}

impl Value {
    /// The value of a JSON document read as type `ty`, as the API server
    /// reads an object under its schema: fields the type does not know are
    /// dropped, integers are doubles where the type is `double`, and strings
    /// are timestamps, durations or bytes where the schema's format says so.
    /// A `dyn` value keeps its JSON shape: integers stay integers, and objects
    /// become maps.
    pub fn from_json(ty: &Type, json: &Json) -> Result<Value, ValueError> {
        let wrong = || ValueError::new(format!("{json} is not a value of type {ty}"));
        Ok(match (ty, json) {
            (_, Json::Null) => Value::Null,
            (Type::Bool, Json::Bool(b)) => Value::Bool(*b),
            (Type::Int, Json::Number(n)) => Value::Int(n.as_i64().ok_or_else(wrong)?),
            (Type::Uint, Json::Number(n)) => Value::Uint(n.as_u64().ok_or_else(wrong)?),
            (Type::Double, Json::Number(n)) => Value::Double(n.as_f64().ok_or_else(wrong)?),
            (Type::String, Json::String(s)) => Value::String(s.clone()),
            (Type::Bytes, Json::String(s)) => Value::Bytes(base64_decode(s).ok_or_else(wrong)?),
            (Type::Timestamp, Json::String(s)) => Value::Timestamp(Timestamp::parse(s)?),
            (Type::Duration, Json::String(s)) => Value::Duration(Duration::parse(s)?),
            (Type::List(item), Json::Array(items)) => Value::List(
                items
                    .iter()
                    .map(|j| Value::from_json(item, j))
                    .collect::<Result<_, _>>()?,
            ),
            (Type::Map(k, v), Json::Object(entries)) if **k == Type::String => Value::Map(
                entries
                    .iter()
                    .map(|(k, j)| Ok((Key::String(k.clone()), Value::from_json(v, j)?)))
                    .collect::<Result<_, ValueError>>()?,
            ),
            (Type::Object(o), Json::Object(entries)) => {
                let mut fields = BTreeMap::new();
                for (k, j) in entries {
                    if let Some(name) = crate::types::field_name(k)
                        && let Some(t) = o.field(&name)
                    {
                        fields.insert(name, Value::from_json(t, j)?);
                    }
                }
                Value::Object(ObjectValue::new(o.clone(), fields))
            }
            (Type::Dyn, j) => dyn_value(j),
            _ => return Err(wrong()),
        })
    }

    /// The value as JSON, as a renderer writes it into an object: timestamps
    /// in RFC 3339, durations in seconds (`90s`), bytes in base64 and library
    /// values as Kubernetes prints them (`1Gi`). An optional is its value.
    ///
    /// Fails on what JSON cannot hold: a map key that is not a string, a
    /// double that is not finite, an empty optional, a type value or a named
    /// format.
    pub fn to_json(&self) -> Result<Json, ValueError> {
        Ok(match self {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Bool(*b),
            Value::Int(i) => Json::from(*i),
            Value::Uint(u) => Json::from(*u),
            Value::Double(d) => serde_json::Number::from_f64(*d)
                .map(Json::Number)
                .ok_or_else(|| ValueError::new(format!("{d} is not a JSON number")))?,
            Value::String(s) => Json::String(s.clone()),
            Value::Bytes(b) => Json::String(base64_encode(b)),
            Value::List(items) => {
                Json::Array(items.iter().map(Value::to_json).collect::<Result<_, _>>()?)
            }
            Value::Map(entries) => Json::Object(
                entries
                    .iter()
                    .map(|(k, v)| match k {
                        Key::String(s) => Ok((s.clone(), v.to_json()?)),
                        other => Err(ValueError::new(format!(
                            "the map key {} is not a string",
                            Value::from(other.clone())
                        ))),
                    })
                    .collect::<Result<_, _>>()?,
            ),
            Value::Timestamp(t) => Json::String(t.to_string()),
            Value::Duration(d) => Json::String(d.to_string()),
            Value::Optional(Some(v)) => v.to_json()?,
            Value::Optional(None) => {
                return Err(ValueError::new("an optional with no value"));
            }
            Value::Object(o) => Json::Object(
                o.fields
                    .iter()
                    .map(|(k, v)| Ok((crate::types::property_name(k).to_owned(), v.to_json()?)))
                    .collect::<Result<_, ValueError>>()?,
            ),
            Value::Opaque(o) if o.type_name == crate::library::FORMAT => {
                return Err(ValueError::new("a named format has no JSON form"));
            }
            Value::Opaque(o) => Json::String(o.text.clone()),
            Value::Type(t) => {
                return Err(ValueError::new(format!(
                    "the type value {t} has no JSON form"
                )));
            }
        })
    }
}

impl From<Key> for Value {
    fn from(k: Key) -> Value {
        match k {
            Key::Bool(b) => Value::Bool(b),
            Key::Int(i) => Value::Int(i),
            Key::Uint(u) => Value::Uint(u),
            Key::String(s) => Value::String(s),
        }
    }
}

impl fmt::Display for Value {
    /// The CEL expression that evaluates to this value, such as
    /// `{"a": [1, 2u, 3.0]}`, `timestamp("2026-12-03T10:00:00Z")` or
    /// `quantity("1Gi")`. An object prints as a map of its fields, which no
    /// expression can build.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => f.write_str("null"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Uint(u) => write!(f, "{u}u"),
            Value::Double(d) => f.write_str(&double_literal(*d)),
            Value::String(s) => f.write_str(&quote(s)),
            Value::Bytes(b) => {
                f.write_str("b\"")?;
                for byte in b {
                    write!(f, "\\x{byte:02x}")?;
                }
                f.write_char('"')
            }
            Value::List(items) => {
                f.write_char('[')?;
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{v}")?;
                }
                f.write_char(']')
            }
            Value::Map(entries) => {
                write_entries(f, entries.iter().map(|(k, v)| (Value::from(k.clone()), v)))
            }
            Value::Object(o) => write_entries(
                f,
                o.fields.iter().map(|(k, v)| (Value::String(k.clone()), v)),
            ),
            Value::Timestamp(t) => write!(f, "timestamp({})", quote(&t.to_string())),
            Value::Duration(d) => write!(f, "duration({})", quote(&d.to_string())),
            Value::Optional(None) => f.write_str("optional.none()"),
            Value::Optional(Some(v)) => write!(f, "optional.of({v})"),
            Value::Opaque(o) => f.write_str(&crate::library::literal(o)),
            Value::Type(t) => f.write_str(t),
        }
    }
}

fn write_entries<'a>(
    f: &mut fmt::Formatter<'_>,
    entries: impl Iterator<Item = (Value, &'a Value)>,
) -> fmt::Result {
    f.write_char('{')?;
    for (i, (k, v)) in entries.enumerate() {
        if i > 0 {
            f.write_str(", ")?;
        }
        write!(f, "{k}: {v}")?;
    }
    f.write_char('}')
}

/// A value with no schema, as Kubernetes decodes JSON: a number is an `int`
/// when it is a whole number that fits, and a `double` otherwise; objects
/// become maps.
fn dyn_value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => n
            .as_i64()
            .map_or_else(|| Value::Double(n.as_f64().unwrap_or(f64::NAN)), Value::Int),
        Json::String(s) => Value::String(s.clone()),
        Json::Array(items) => Value::List(items.iter().map(dyn_value).collect()),
        Json::Object(entries) => Value::Map(
            entries
                .iter()
                .map(|(k, j)| (Key::String(k.clone()), dyn_value(j)))
                .collect(),
        ),
    }
}

/// A double as a CEL literal that reads back as the same double.
fn double_literal(d: f64) -> String {
    if d.is_nan() {
        return "double(\"NaN\")".into();
    }
    if d.is_infinite() {
        return if d > 0.0 {
            "double(\"Infinity\")".into()
        } else {
            "double(\"-Infinity\")".into()
        };
    }
    let text = format!("{d:?}");
    if text.contains(['.', 'e', 'E']) {
        text
    } else {
        format!("{text}.0")
    }
}

/// A CEL string literal.
pub(crate) fn quote(text: &str) -> String {
    let mut s = String::with_capacity(text.len() + 2);
    s.push('"');
    for c in text.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                let _ = write!(s, "\\u{:04x}", c as u32);
            }
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

/// Standard base64: written with padding, read with or without it.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Standard base64 with padding, as JSON holds bytes.
fn base64_encode(bytes: &[u8]) -> String {
    BASE64.encode(bytes)
}

/// Standard base64, padded or not; `None` for any other character, or for
/// bits left over that a canonical encoding does not have.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    BASE64.decode(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn timestamps_round_trip() {
        for text in [
            "2026-12-02T10:00:00Z",
            "1969-12-31T23:59:59.5Z",
            "2000-02-29T00:00:00.000000001Z",
        ] {
            assert_eq!(Timestamp::parse(text).unwrap().to_string(), text);
        }
        let t = Timestamp::parse("2026-12-02T12:00:00+02:00").unwrap();
        assert_eq!(t.to_string(), "2026-12-02T10:00:00Z");
        assert!(Timestamp::parse("10000-01-01T00:00:00Z").is_err());
        assert!(Timestamp::new(0, 1_000_000_000).is_none());
    }

    #[test]
    fn durations_parse_as_go_does() {
        let d = |s: &str| Duration::parse(s).map(|d| d.to_string());
        assert_eq!(d("1h30m").unwrap(), "5400s");
        assert_eq!(d("1.5s").unwrap(), "1.5s");
        assert_eq!(d("-250ms").unwrap(), "-0.25s");
        assert_eq!(d("1µs").unwrap(), "0.000001s");
        assert_eq!(d(".5h").unwrap(), "1800s");
        assert_eq!(d("1.h").unwrap(), "3600s");
        assert_eq!(d("0").unwrap(), "0s");
        for bad in ["5", "", "-", "1x", "h", ".h", "99999999999999999999h", "1é"] {
            assert!(Duration::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn literals_read_back() {
        assert_eq!(Value::Double(3.0).to_string(), "3.0");
        assert_eq!(Value::Double(1e300).to_string(), "1e300");
        assert_eq!(Value::Double(f64::NAN).to_string(), "double(\"NaN\")");
        assert_eq!(Value::Uint(7).to_string(), "7u");
        assert_eq!(Value::String("a\"b\n".into()).to_string(), r#""a\"b\n""#);
        assert_eq!(Value::Bytes(vec![0, 255]).to_string(), r#"b"\x00\xff""#);
        let m = Value::Map(BTreeMap::from([
            (Key::String("b".into()), Value::Int(2)),
            (Key::String("a".into()), Value::Optional(None)),
        ]));
        assert_eq!(m.to_string(), r#"{"a": optional.none(), "b": 2}"#);
    }

    #[test]
    fn json_round_trips_through_a_schema() {
        let ty = Type::from_schema(
            "p",
            &json!({"type": "object", "properties": {
                "ratio": {"type": "number"},
                "n": {"type": "integer"},
                "key": {"type": "string", "format": "byte"},
                "at": {"type": "string", "format": "date-time"},
                "every": {"type": "string", "format": "duration"},
                "labels": {"type": "object", "additionalProperties": {"type": "string"}},
                "extra": {"x-kubernetes-preserve-unknown-fields": true, "type": "object"},
            }}),
        );
        let input = json!({
            "ratio": 2, "n": 3, "gone": 1, "key": "AP8=",
            "at": "2026-12-03T10:00:00+01:00", "every": "1m30s",
            "labels": {"a": "b"}, "extra": {"big": 18446744073709551615u64, "x": [1.5]},
        });
        let v = Value::from_json(&ty, &input).unwrap();
        let Value::Object(o) = &v else {
            panic!("an object")
        };
        assert_eq!(o.fields()["ratio"], Value::Double(2.0));
        assert_eq!(o.fields()["key"], Value::Bytes(vec![0, 255]));
        assert!(!o.fields().contains_key("gone"));
        assert_eq!(
            v.to_json().unwrap(),
            json!({
                "ratio": 2.0, "n": 3, "key": "AP8=",
                "at": "2026-12-03T09:00:00Z", "every": "90s",
                "labels": {"a": "b"}, "extra": {"big": 18446744073709551615.0, "x": [1.5]},
            })
        );
    }

    #[test]
    fn json_refuses_what_it_cannot_hold() {
        assert!(Value::Double(f64::INFINITY).to_json().is_err());
        assert!(Value::Optional(None).to_json().is_err());
        assert!(Value::Type("int".into()).to_json().is_err());
        let int_keys = Value::Map(BTreeMap::from([(Key::Int(1), Value::Null)]));
        assert!(int_keys.to_json().is_err());
        assert_eq!(
            Value::Optional(Some(Box::new(Value::Int(1))))
                .to_json()
                .unwrap(),
            json!(1)
        );
        assert!(Value::from_json(&Type::Int, &json!("1")).is_err());
        assert!(Value::from_json(&Type::Int, &json!(1.5)).is_err());
    }

    #[test]
    fn base64_is_standard_and_strict() {
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"\xff\xfe\xfd\xfc", "//79/A=="),
        ] {
            assert_eq!(base64_encode(bytes), text);
            assert_eq!(base64_decode(text).as_deref(), Some(bytes));
        }
        assert_eq!(base64_decode("Zg").as_deref(), Some(&b"f"[..]));
        for bad in ["Z", "Zh==", "Zg===", "Z-==", "é"] {
            assert_eq!(base64_decode(bad), None, "{bad}");
        }
    }
}
