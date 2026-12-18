//! CEL types: the types of variables, derived from OpenAPI v3 schemas as the
//! Kubernetes API server derives them for validation rules, and the types the
//! checker gives expressions.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use cel_core::CelType;
use serde_json::Value as Json;

/// A CEL type.
#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    /// `bool`.
    Bool,
    /// `int`, a signed 64-bit integer.
    Int,
    /// `uint`, an unsigned 64-bit integer.
    Uint,
    /// `double`.
    Double,
    /// `string`.
    String,
    /// `bytes`.
    Bytes,
    /// `google.protobuf.Timestamp`: a schema string with `format: date-time`.
    Timestamp,
    /// `google.protobuf.Duration`: a schema string with `format: duration`.
    Duration,
    /// `null_type`.
    Null,
    /// `dyn`: any value, checked only when the expression runs.
    Dyn,
    /// `list(T)`.
    List(Box<Type>),
    /// `map(K, V)`: a schema object with `additionalProperties` is a map with
    /// string keys.
    Map(Box<Type>, Box<Type>),
    /// An object with `properties`, typed field by field.
    Object(Arc<ObjectType>),
    /// `optional_type(T)`, the type of `a.?b` and `optional.of(x)`.
    Optional(Box<Type>),
    /// `type(T)`, the type of a type value such as `type(1)`.
    Type(Box<Type>),
    /// A type a library defines, such as `kubernetes.Quantity`.
    Opaque(String),
}

/// The type of a schema object: its fields and their types. Its name is
/// unique within an environment, and names it in messages.
#[derive(Debug, PartialEq)]
pub struct ObjectType {
    name: String,
    fields: BTreeMap<String, Type>,
}

impl ObjectType {
    /// An object type with these fields.
    pub fn new(name: impl Into<String>, fields: BTreeMap<String, Type>) -> ObjectType {
        ObjectType {
            name: name.into(),
            fields,
        }
    }

    /// The type's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The fields, by name.
    pub fn fields(&self) -> &BTreeMap<String, Type> {
        &self.fields
    }

    /// A field's type.
    pub fn field(&self, name: &str) -> Option<&Type> {
        self.fields.get(name)
    }
}

impl Type {
    /// The type of values matching an OpenAPI v3 schema, as the API server
    /// maps a CRD's schema for its validation rules. `name` names the object
    /// type at the schema's root; nested objects are named by their path from
    /// it, such as `params.resources` or `params.users.@items`.
    ///
    /// - `integer`, `number`, `boolean` and `string` map to `int`, `double`,
    ///   `bool` and `string`; a string with `format: date-time`, `duration`
    ///   or `byte` to a timestamp, a duration or bytes.
    /// - An `array` is a list of its `items`' type.
    /// - An `object` with `properties` is an object type. Without them, one
    ///   with an `additionalProperties` schema is a map from strings, and one
    ///   with `x-kubernetes-preserve-unknown-fields` or
    ///   `additionalProperties: true` is `dyn`.
    /// - `x-kubernetes-int-or-string`, and a schema with no type, are `dyn`.
    /// - A schema marked `x-kubernetes-embedded-resource` is typed as
    ///   [`Type::from_resource_schema`] types it.
    ///
    /// A property named by a word CEL reserves, such as `namespace`, is
    /// read as `__namespace__`, as the API server escapes it. Any other
    /// property whose name is not a CEL identifier is left out: the API
    /// server reaches it only through an escaped name, which templates do
    /// not use.
    pub fn from_schema(name: &str, schema: &Json) -> Type {
        map_schema(name, schema, false)
    }

    /// The type of a Kubernetes object with this schema, such as a CRD
    /// version's `openAPIV3Schema`: [`Type::from_schema`]'s type, in which
    /// `apiVersion`, `kind` and `metadata` with its `name`, `generateName` and
    /// `namespace`, read as `__namespace__`, are typed even when the schema
    /// leaves them out, as the API server types them at an object's root.
    pub fn from_resource_schema(name: &str, schema: &Json) -> Type {
        map_schema(name, schema, true)
    }

    /// Every object type in this type, each once, by name.
    pub(crate) fn objects(&self, out: &mut BTreeMap<String, Arc<ObjectType>>) {
        match self {
            Type::List(t) | Type::Optional(t) | Type::Type(t) => t.objects(out),
            Type::Map(k, v) => {
                k.objects(out);
                v.objects(out);
            }
            Type::Object(o) => {
                if out.contains_key(&o.name) {
                    return;
                }
                out.insert(o.name.clone(), o.clone());
                for t in o.fields.values() {
                    t.objects(out);
                }
            }
            _ => {}
        }
    }

    /// The checker's type for this type.
    pub(crate) fn to_core(&self) -> CelType {
        match self {
            Type::Bool => CelType::Bool,
            Type::Int => CelType::Int,
            Type::Uint => CelType::UInt,
            Type::Double => CelType::Double,
            Type::String => CelType::String,
            Type::Bytes => CelType::Bytes,
            Type::Timestamp => CelType::Timestamp,
            Type::Duration => CelType::Duration,
            Type::Null => CelType::Null,
            Type::Dyn => CelType::Dyn,
            Type::List(t) => CelType::list(t.to_core()),
            Type::Map(k, v) => CelType::map(k.to_core(), v.to_core()),
            Type::Object(o) => CelType::message(&o.name),
            Type::Optional(t) => CelType::optional(t.to_core()),
            Type::Type(t) => CelType::type_of(t.to_core()),
            Type::Opaque(name) => CelType::abstract_type(name, &[]),
        }
    }

    /// This crate's type for a type the checker gave, with object types
    /// looked up by name.
    pub(crate) fn from_core(t: &CelType, objects: &BTreeMap<String, Arc<ObjectType>>) -> Type {
        let of = |t: &CelType| Box::new(Type::from_core(t, objects));
        match t {
            CelType::Bool => Type::Bool,
            CelType::Int => Type::Int,
            CelType::UInt => Type::Uint,
            CelType::Double => Type::Double,
            CelType::String => Type::String,
            CelType::Bytes => Type::Bytes,
            CelType::Timestamp => Type::Timestamp,
            CelType::Duration => Type::Duration,
            CelType::Null => Type::Null,
            CelType::List(e) => Type::List(of(e)),
            CelType::Map(k, v) => Type::Map(of(k), of(v)),
            CelType::Optional(t) => Type::Optional(of(t)),
            CelType::Type(t) => Type::Type(of(t)),
            CelType::Message(name) => objects.get(name.as_ref()).map_or_else(
                || Type::Opaque(name.to_string()),
                |o| Type::Object(o.clone()),
            ),
            CelType::Abstract { name, .. } => Type::Opaque(name.to_string()),
            // Type variables the checker left unbound, error types, and the
            // protobuf kinds no schema produces.
            CelType::Dyn
            | CelType::TypeVar(_)
            | CelType::TypeParam(_)
            | CelType::Error
            | CelType::Wrapper(_)
            | CelType::Enum(_)
            | CelType::Function { .. } => Type::Dyn,
        }
    }
}

impl fmt::Display for Type {
    /// The type's name as cel-go prints it: `list(string)`,
    /// `map(string, int)`, `google.protobuf.Timestamp`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Bool => f.write_str("bool"),
            Type::Int => f.write_str("int"),
            Type::Uint => f.write_str("uint"),
            Type::Double => f.write_str("double"),
            Type::String => f.write_str("string"),
            Type::Bytes => f.write_str("bytes"),
            Type::Timestamp => f.write_str("google.protobuf.Timestamp"),
            Type::Duration => f.write_str("google.protobuf.Duration"),
            Type::Null => f.write_str("null_type"),
            Type::Dyn => f.write_str("dyn"),
            Type::List(t) => write!(f, "list({t})"),
            Type::Map(k, v) => write!(f, "map({k}, {v})"),
            Type::Object(o) => f.write_str(&o.name),
            Type::Optional(t) => write!(f, "optional_type({t})"),
            Type::Type(t) => write!(f, "type({t})"),
            Type::Opaque(name) => f.write_str(name),
        }
    }
}

fn map_schema(name: &str, schema: &Json, resource: bool) -> Type {
    let flag = |key: &str| schema.get(key).and_then(Json::as_bool).unwrap_or(false);
    if flag("x-kubernetes-int-or-string") {
        return Type::Dyn;
    }
    let resource = resource || flag("x-kubernetes-embedded-resource");
    match schema.get("type").and_then(Json::as_str) {
        Some("boolean") => Type::Bool,
        Some("integer") => Type::Int,
        Some("number") => Type::Double,
        Some("string") => match schema.get("format").and_then(Json::as_str) {
            Some("date-time") => Type::Timestamp,
            Some("duration") => Type::Duration,
            Some("byte") => Type::Bytes,
            _ => Type::String,
        },
        Some("array") => {
            let items = schema.get("items").unwrap_or(&Json::Null);
            Type::List(Box::new(map_schema(
                &format!("{name}.@items"),
                items,
                false,
            )))
        }
        Some("object") => object(
            name,
            schema,
            resource,
            flag("x-kubernetes-preserve-unknown-fields"),
        ),
        _ => Type::Dyn,
    }
}

fn object(name: &str, schema: &Json, resource: bool, preserve_unknown: bool) -> Type {
    let properties = schema.get("properties").and_then(Json::as_object);
    if properties.is_none() && !resource {
        if let Some(additional) = schema.get("additionalProperties").filter(|a| a.is_object()) {
            return Type::Map(
                Box::new(Type::String),
                Box::new(map_schema(&format!("{name}.@values"), additional, false)),
            );
        }
        if preserve_unknown || schema.get("additionalProperties") == Some(&Json::Bool(true)) {
            return Type::Dyn;
        }
    }
    let mut fields = BTreeMap::new();
    for (field, sub) in properties.into_iter().flatten() {
        if let Some(escaped) = field_name(field) {
            let ty = map_schema(&format!("{name}.{escaped}"), sub, false);
            fields.insert(escaped, ty);
        }
    }
    if resource {
        fields.entry("apiVersion".into()).or_insert(Type::String);
        fields.entry("kind".into()).or_insert(Type::String);
        let metadata = ObjectType::new(
            format!("{name}.metadata"),
            BTreeMap::from([
                ("name".into(), Type::String),
                ("generateName".into(), Type::String),
                ("__namespace__".into(), Type::String),
            ]),
        );
        fields.insert("metadata".into(), Type::Object(Arc::new(metadata)));
    }
    Type::Object(Arc::new(ObjectType::new(name, fields)))
}

/// The name expressions read a property by: its own name, or for a reserved
/// word such as `namespace`, `__namespace__`, as the API server escapes it;
/// `None` for a name that is not an identifier.
pub(crate) fn field_name(name: &str) -> Option<String> {
    if RESERVED.contains(&name) {
        Some(format!("__{name}__"))
    } else {
        is_identifier(name).then(|| name.to_owned())
    }
}

/// The property a field name of [`field_name`] reads: `namespace` for
/// `__namespace__`.
pub(crate) fn property_name(field: &str) -> &str {
    field
        .strip_prefix("__")
        .and_then(|f| f.strip_suffix("__"))
        .filter(|f| RESERVED.contains(f))
        .unwrap_or(field)
}

/// The words CEL reserves, which no identifier may be.
const RESERVED: [&str; 20] = [
    "true",
    "false",
    "null",
    "in",
    "as",
    "break",
    "const",
    "continue",
    "else",
    "for",
    "function",
    "if",
    "import",
    "let",
    "loop",
    "package",
    "namespace",
    "return",
    "var",
    "void",
];

/// Whether a property name is a CEL identifier that is not a reserved word.
fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !RESERVED.contains(&name)
}

/// The OpenAPI v3 schema of a CRD's storage version, the version the API
/// server keeps objects in.
pub fn crd_schema(crd: &Json) -> Result<&Json, String> {
    let versions = crd
        .pointer("/spec/versions")
        .and_then(Json::as_array)
        .ok_or("the CRD has no spec.versions")?;
    let version = versions
        .iter()
        .find(|v| v.get("storage") == Some(&Json::Bool(true)))
        .ok_or("the CRD has no storage version")?;
    version
        .pointer("/schema/openAPIV3Schema")
        .ok_or_else(|| "the CRD's storage version has no schema".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn schemas_map_as_the_api_server_maps_them() {
        let schema = json!({
            "type": "object",
            "properties": {
                "instances": {"type": "integer"},
                "ratio": {"type": "number"},
                "port": {"x-kubernetes-int-or-string": true},
                "created": {"type": "string", "format": "date-time"},
                "timeout": {"type": "string", "format": "duration"},
                "key": {"type": "string", "format": "byte"},
                "labels": {"type": "object", "additionalProperties": {"type": "string"}},
                "extra": {"type": "object", "x-kubernetes-preserve-unknown-fields": true},
                "anything": {"type": "object", "additionalProperties": true},
                "untyped": {},
                "roles": {"type": "array", "items": {"type": "object", "properties": {"name": {"type": "string"}}}},
                "bad-name": {"type": "string"},
                "in": {"type": "string"},
            }
        });
        let Type::Object(o) = Type::from_schema("p", &schema) else {
            panic!("an object")
        };
        assert_eq!(o.name(), "p");
        let field = |n: &str| o.field(n).map(ToString::to_string);
        assert_eq!(field("instances").as_deref(), Some("int"));
        assert_eq!(field("ratio").as_deref(), Some("double"));
        assert_eq!(field("port").as_deref(), Some("dyn"));
        assert_eq!(
            field("created").as_deref(),
            Some("google.protobuf.Timestamp")
        );
        assert_eq!(
            field("timeout").as_deref(),
            Some("google.protobuf.Duration")
        );
        assert_eq!(field("key").as_deref(), Some("bytes"));
        assert_eq!(field("labels").as_deref(), Some("map(string, string)"));
        assert_eq!(field("extra").as_deref(), Some("dyn"));
        assert_eq!(field("anything").as_deref(), Some("dyn"));
        assert_eq!(field("untyped").as_deref(), Some("dyn"));
        assert_eq!(field("roles").as_deref(), Some("list(p.roles.@items)"));
        assert_eq!(field("bad-name"), None);
        assert_eq!(field("in"), None);
    }

    #[test]
    fn a_property_named_by_a_reserved_word_is_read_escaped() {
        let schema = json!({"type": "object", "properties": {
            "namespace": {"type": "string"},
            "name": {"type": "string"},
        }});
        let ty = Type::from_schema("ref", &schema);
        let Type::Object(o) = &ty else {
            panic!("an object")
        };
        assert_eq!(o.field("__namespace__"), Some(&Type::String));
        assert_eq!(o.field("namespace"), None);
        let json = json!({"name": "shared", "namespace": "gateway-system"});
        let value = crate::Value::from_json(&ty, &json).expect("a value");
        let env = crate::Env::new([("ref", ty.clone())]).expect("an env");
        let program = env.compile("ref.__namespace__").expect("compiles");
        let bindings = crate::Bindings::new().with("ref", value.clone());
        assert_eq!(
            program.eval(&bindings).expect("evaluates"),
            crate::Value::String("gateway-system".into())
        );
        assert_eq!(value.to_json().expect("JSON"), json);
    }

    #[test]
    fn resources_have_their_metadata_typed() {
        let schema = json!({"type": "object", "properties": {"spec": {"type": "object"}}});
        let Type::Object(o) = Type::from_resource_schema("db", &schema) else {
            panic!("an object")
        };
        assert_eq!(o.field("kind"), Some(&Type::String));
        let Some(Type::Object(m)) = o.field("metadata") else {
            panic!("metadata is an object")
        };
        assert_eq!(m.name(), "db.metadata");
        assert_eq!(m.field("generateName"), Some(&Type::String));
        assert_eq!(m.field("__namespace__"), Some(&Type::String));
        // Without properties or additionalProperties, a nested object has no
        // fields.
        assert_eq!(
            o.field("spec").map(ToString::to_string).as_deref(),
            Some("db.spec")
        );
    }

    #[test]
    fn crd_schema_is_the_storage_versions() {
        let crd = json!({"spec": {"versions": [
            {"name": "v1alpha1", "storage": false, "schema": {"openAPIV3Schema": {"type": "string"}}},
            {"name": "v1", "storage": true, "schema": {"openAPIV3Schema": {"type": "object"}}},
        ]}});
        assert_eq!(crd_schema(&crd), Ok(&json!({"type": "object"})));
        assert!(crd_schema(&json!({"spec": {"versions": []}})).is_err());
    }
}
