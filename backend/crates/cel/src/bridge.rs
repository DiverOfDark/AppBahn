//! The bridge to the engine: schema objects as messages of a registry that the
//! checker and the interpreter both read, and conversions between this
//! crate's values and the engine's.

use std::any::Any;
use std::collections::BTreeMap;
use std::sync::Arc;

use cel_core::{
    CelType, EvalError as CoreError, EvalErrorKind, MapKey, MessageValue, OptionalValue,
    ProtoRegistry, ProtoTypeResolver, ResolvedProtoType, StructFieldValue, Value as V,
};

use crate::error::EvalError;
use crate::library;
use crate::types::ObjectType;
use crate::value::{Duration, Key, ObjectValue, Timestamp, Value};

/// The object types of an environment, by name.
pub(crate) type Objects = BTreeMap<String, Arc<ObjectType>>;

/// A schema object's value in the engine: the fields that are set.
#[derive(Clone, Debug)]
struct CoreObject {
    ty: Arc<ObjectType>,
    fields: BTreeMap<String, V>,
}

impl MessageValue for CoreObject {
    fn type_name(&self) -> &str {
        self.ty.name()
    }

    fn eq_message(&self, other: &dyn MessageValue) -> bool {
        other
            .as_any()
            .downcast_ref::<CoreObject>()
            .is_some_and(|o| o.ty.name() == self.ty.name() && o.fields == self.fields)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_boxed(&self) -> Box<dyn MessageValue> {
        Box::new(self.clone())
    }

    fn is_default(&self) -> Option<bool> {
        Some(self.fields.is_empty())
    }
}

/// The engine's value for a binding.
pub(crate) fn to_core(v: &Value) -> Result<V, EvalError> {
    Ok(match v {
        Value::Null => V::Null,
        Value::Bool(b) => V::Bool(*b),
        Value::Int(i) => V::Int(*i),
        Value::Uint(u) => V::UInt(*u),
        Value::Double(d) => V::Double(*d),
        Value::String(s) => V::String(s.as_str().into()),
        Value::Bytes(b) => V::Bytes(b.as_slice().into()),
        Value::List(items) => V::List(
            items
                .iter()
                .map(to_core)
                .collect::<Result<Vec<_>, _>>()?
                .into(),
        ),
        Value::Map(entries) => V::map(
            entries
                .iter()
                .map(|(k, v)| Ok((map_key(k), to_core(v)?)))
                .collect::<Result<Vec<_>, EvalError>>()?,
        ),
        Value::Timestamp(t) => V::Timestamp(t.to_core()),
        Value::Duration(d) => V::Duration(d.to_core()),
        Value::Optional(None) => V::Optional(OptionalValue::none()),
        Value::Optional(Some(v)) => V::Optional(OptionalValue::some(to_core(v)?)),
        Value::Object(o) => V::Message(Box::new(CoreObject {
            ty: o.object_type().clone(),
            fields: o
                .fields()
                .iter()
                .map(|(k, v)| Ok((k.clone(), to_core(v)?)))
                .collect::<Result<_, EvalError>>()?,
        })),
        Value::Opaque(o) => {
            return Err(EvalError::Failed(format!(
                "a {} cannot be bound to a variable",
                o.type_name()
            )));
        }
        Value::Type(t) => {
            return Err(EvalError::Failed(format!(
                "the type value {t} cannot be bound to a variable"
            )));
        }
    })
}

fn map_key(k: &Key) -> MapKey {
    match k {
        Key::Bool(b) => MapKey::Bool(*b),
        Key::Int(i) => MapKey::Int(*i),
        Key::Uint(u) => MapKey::UInt(*u),
        Key::String(s) => MapKey::String(s.as_str().into()),
    }
}

/// This crate's value for a result of the engine; an error result is the
/// expression's failure. Each value converted takes a step of `steps`, as a
/// result can hold one list many times over and so be far larger than the
/// work that built it; when the steps run out, the conversion fails with
/// `None`.
pub(crate) fn from_core(v: &V, steps: &mut u64) -> Option<Result<Value, EvalError>> {
    let mut convert = Convert { steps };
    match convert.value(v) {
        Ok(v) => Some(Ok(v)),
        Err(Stop::Error(e)) => Some(Err(e)),
        Err(Stop::Budget) => None,
    }
}

enum Stop {
    Error(EvalError),
    Budget,
}

impl From<EvalError> for Stop {
    fn from(e: EvalError) -> Stop {
        Stop::Error(e)
    }
}

struct Convert<'a> {
    steps: &'a mut u64,
}

impl Convert<'_> {
    fn value(&mut self, v: &V) -> Result<Value, Stop> {
        *self.steps = self.steps.checked_sub(1).ok_or(Stop::Budget)?;
        Ok(match v {
            V::Null => Value::Null,
            V::Bool(b) => Value::Bool(*b),
            V::Int(i) => Value::Int(*i),
            V::UInt(u) => Value::Uint(*u),
            V::Double(d) => Value::Double(*d),
            V::String(s) => Value::String(s.to_string()),
            V::Bytes(b) => Value::Bytes(b.to_vec()),
            V::List(items) => Value::List(
                items
                    .iter()
                    .map(|v| self.value(v))
                    .collect::<Result<_, _>>()?,
            ),
            V::Map(m) => Value::Map(
                m.iter()
                    .map(|(k, v)| Ok((from_key(k), self.value(v)?)))
                    .collect::<Result<_, Stop>>()?,
            ),
            V::Timestamp(t) => Value::Timestamp(
                u32::try_from(t.nanos)
                    .ok()
                    .and_then(|nanos| Timestamp::new(t.seconds, nanos))
                    .ok_or_else(|| EvalError::Failed("timestamp out of range".into()))?,
            ),
            V::Duration(d) => Value::Duration(
                Duration::from_core(d)
                    .ok_or_else(|| EvalError::Failed("duration out of range".into()))?,
            ),
            V::Optional(OptionalValue::Some(v)) => Value::Optional(Some(Box::new(self.value(v)?))),
            V::Optional(OptionalValue::None) => Value::Optional(None),
            V::Message(m) => {
                if let Some(o) = m.as_any().downcast_ref::<CoreObject>() {
                    Value::Object(ObjectValue::new(
                        o.ty.clone(),
                        o.fields
                            .iter()
                            .map(|(k, v)| Ok((k.clone(), self.value(v)?)))
                            .collect::<Result<_, Stop>>()?,
                    ))
                } else if let Some(o) = library::opaque(m.as_ref()) {
                    Value::Opaque(o)
                } else {
                    return Err(EvalError::Failed(format!(
                        "a value of type {} has no form here",
                        m.type_name()
                    ))
                    .into());
                }
            }
            V::Type(t) => Value::Type(t.name.to_string()),
            V::Enum(e) => Value::Int(i64::from(e.value)),
            V::Error(e) => return Err(EvalError::Failed(e.to_string()).into()),
        })
    }
}

fn from_key(k: &MapKey) -> Key {
    match k {
        MapKey::String(s) => Key::String(s.to_string()),
        MapKey::Int(i) => Key::Int(*i),
        MapKey::UInt(u) => Key::Uint(*u),
        MapKey::Bool(b) => Key::Bool(*b),
    }
}

/// The schema object types of an environment, for the checker (field types)
/// and the interpreter (field values). Object types have no names an
/// expression can write, so an expression can read objects but not build them.
#[derive(Debug)]
pub(crate) struct Registry {
    objects: Arc<Objects>,
}

impl Registry {
    pub(crate) fn new(objects: Arc<Objects>) -> Registry {
        Registry { objects }
    }
}

impl ProtoTypeResolver for Registry {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_field_type(&self, message: &str, field: &str) -> Option<CelType> {
        self.objects.get(message)?.field(field).map(|t| t.to_core())
    }

    fn has_message(&self, message: &str) -> bool {
        self.objects.contains_key(message)
    }

    fn is_extension(&self, _message: &str, _ext_name: &str) -> bool {
        false
    }

    fn get_enum_value(&self, _enum_name: &str, _value_name: &str) -> Option<i32> {
        None
    }

    fn resolve_qualified(&self, _parts: &[&str], _container: &str) -> Option<ResolvedProtoType> {
        None
    }

    fn resolve_message_name(&self, _name: &str, _container: &str) -> Option<String> {
        None
    }

    fn message_field_names(&self, message: &str) -> Option<Vec<String>> {
        Some(
            self.objects
                .get(message)?
                .fields()
                .keys()
                .cloned()
                .collect(),
        )
    }
}

impl ProtoRegistry for Registry {
    fn construct_message(
        &self,
        type_name: &str,
        _fields: &[StructFieldValue],
        _strong_enums: bool,
    ) -> V {
        V::error(CoreError::invalid_argument(format!(
            "an object of type {type_name} cannot be built"
        )))
    }

    fn message_field_access(
        &self,
        msg: &dyn MessageValue,
        field: &str,
        optional: bool,
        _strong_enums: bool,
    ) -> V {
        let Some(o) = msg.as_any().downcast_ref::<CoreObject>() else {
            return V::error(CoreError::field_not_found(field));
        };
        match (o.fields.get(field), optional) {
            (Some(v), false) => v.clone(),
            (Some(v), true) => V::Optional(OptionalValue::some(v.clone())),
            (None, true) => V::Optional(OptionalValue::none()),
            // cel-go's message for a field that is not set.
            (None, false) => V::error(CoreError::new(
                EvalErrorKind::KeyNotFound,
                format!("no such key: {field}"),
            )),
        }
    }

    fn message_has_field(&self, msg: &dyn MessageValue, field: &str) -> V {
        V::Bool(
            msg.as_any()
                .downcast_ref::<CoreObject>()
                .is_some_and(|o| o.fields.contains_key(field)),
        )
    }

    fn get_extension_value(
        &self,
        _msg: &dyn MessageValue,
        _ext: &str,
        _optional: bool,
        _strong: bool,
    ) -> Option<V> {
        None
    }

    fn has_extension(&self, _msg: &dyn MessageValue, _ext: &str) -> Option<bool> {
        None
    }
}
