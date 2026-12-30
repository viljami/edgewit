//! JSON as the values of a script, and back.

use edgewit_painless::{
    map::{Kept, Map},
    types::{Num, Type},
    value::{ListKind, MapKind, Object, Value, class_of, compare, entries, items, show_float},
};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use num_bigint::BigInt;
use num_traits::ToPrimitive;

use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{self, Field, Kind, Node},
};

/// How deep the lists and objects may lie in each other that a script leaves in a document.
const DEEPEST: usize = 500;

/// How many values a script may leave in a document.
const MOST: usize = 10_000_000;

/// How many bytes of texts and names a script may leave in a document: twice what a request may bring. A script holds a text
/// once that it leaves in a million places, and the document has a copy for each.
const LARGEST: usize = 200_000_000;

/// What was written so far.
#[derive(Default)]
pub(super) struct Written {
    pub(super) values: usize,
    pub(super) bytes: usize,
}

impl Written {
    /// Counts one more value, which is in `depth` others.
    pub(super) fn value(&mut self, depth: usize) -> Result<(), IndexError> {
        self.values += 1;
        let why = if depth > DEEPEST {
            format!("a script may not leave more than [{DEEPEST}] objects in each other")
        } else if self.values > MOST {
            format!("a script may not leave more than [{MOST}] values")
        } else {
            return Ok(());
        };
        Err(IndexError::illegal_argument(why))
    }

    pub(super) fn text(&mut self, text: &str) -> Result<String, IndexError> {
        self.bytes = self.bytes.saturating_add(text.len());
        if self.bytes > LARGEST {
            let why = format!("a script may not leave more than [{LARGEST}] bytes");
            return Err(IndexError::illegal_argument(why));
        }
        Ok(text.to_owned())
    }
}

/// Reads `text`, of which the last of several fields with one name counts.
///
/// # Errors
///
/// 400 `json_parse_exception`.
pub fn node(text: &str) -> Result<Node, IndexError> {
    json_tree::parse_repeated(text)
        .map_err(|why| IndexError::of(ErrorKind::JsonParseException, why))
}

/// The value of `node`, with objects that keep the order of their fields.
#[must_use]
pub fn given(node: &Node) -> Value {
    match &node.kind {
        Kind::Null => Value::Null,
        Kind::Bool(flag) => Value::Bool(*flag),
        Kind::String(text) => Value::text(text.as_str()),
        Kind::Array(nodes) => Value::list(nodes.iter().map(given).collect()),
        Kind::Object(fields) => object(fields, MapKind::Linked),
        Kind::Number(whole) => number(whole),
    }
}

/// A map of `fields`.
pub(crate) fn object(fields: &[Field], kind: MapKind) -> Value {
    let kept = match kind {
        MapKind::Linked => Kept::Linked,
        _ => Kept::Hashed,
    };
    let mut map = Map::for_items(kept, fields.len());
    for field in fields {
        // Texts can always be compared.
        let _ = map.put(
            Value::text(field.name.as_str()),
            given(&field.value),
            &mut compare,
        );
    }
    Value::map(kind, map)
}

/// The value of `json`, whose lists and objects cannot be changed if they are [`MapKind::Shown`].
pub(crate) fn value_of(json: &serde_json::Value, kind: MapKind) -> Value {
    use serde_json::Value as Json;

    match json {
        Json::Null => Value::Null,
        Json::Bool(flag) => Value::Bool(*flag),
        Json::String(text) => Value::text(text.as_str()),
        Json::Array(items) => {
            let items: Vec<Value> = items.iter().map(|item| value_of(item, kind)).collect();
            let list = if kind == MapKind::Shown {
                ListKind::Shown
            } else {
                ListKind::Array
            };
            Value::object(Object::List(list, items.into()))
        }
        Json::Object(fields) => object_of(fields, kind),
        Json::Number(whole) => number(whole),
    }
}

/// `fields` as a map of `kind`, whose lists and objects cannot be changed either if that one cannot.
#[must_use]
pub fn object_of(fields: &serde_json::Map<String, serde_json::Value>, kind: MapKind) -> Value {
    let mut map = Map::for_items(Kept::Hashed, fields.len());
    for (name, value) in fields {
        // Texts can always be compared.
        let _ = map.put(
            Value::text(name.as_str()),
            value_of(value, kind),
            &mut compare,
        );
    }
    Value::map(kind, map)
}

/// The least of Java's types that a number of a document has.
fn number(of: &serde_json::Number) -> Value {
    match of.as_i64() {
        Some(whole) => i32::try_from(whole).map_or(Value::Long(whole), Value::Int),
        None => match of.as_u64() {
            Some(whole) => Value::object(Object::Big(whole.into())),
            None => of.as_f64().map_or(Value::Null, Value::Double),
        },
    }
}

/// What a script left, as JSON.
///
/// # Errors
///
/// 400 for a value that JSON has none for, and for one that is nested too deep; 500 for an object with a
/// key that is not a text, as in OpenSearch.
pub fn left(value: &Value) -> Result<serde_json::Value, IndexError> {
    write(value, 0, &mut Written::default())
}

fn write(
    value: &Value,
    depth: usize,
    so_far: &mut Written,
) -> Result<serde_json::Value, IndexError> {
    so_far.value(depth)?;
    Ok(match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(flag) => (*flag).into(),
        Value::Byte(number) => (*number).into(),
        Value::Short(number) => (*number).into(),
        Value::Int(number) => (*number).into(),
        Value::Long(number) => (*number).into(),
        // As Java shows it: `0.1` stays `0.1`.
        Value::Float(number) => decimal(show_float(*number).parse().unwrap_or(f64::NAN)),
        Value::Double(number) => decimal(*number),
        Value::Text(text) => so_far.text(text)?.into(),
        Value::Char(_) => return Err(unknown(value)),
        Value::Object(object) => {
            match &**object {
                Object::Map(..) => return map(value, depth, so_far),
                Object::Point(lat, lon) => {
                    return Ok(serde_json::json!({"lat": decimal(*lat), "lon": decimal(*lon)}));
                }
                Object::Bytes(bytes) => {
                    return Ok(so_far.text(&BASE64_STANDARD.encode(bytes))?.into());
                }
                Object::Big(number) => return Ok(whole(number)),
                Object::Time(time) => {
                    let text = edgewit_painless::time::json(time);
                    return text.map(Into::into).ok_or_else(|| unknown(value));
                }
                Object::Lookup(lookup) => {
                    if let Some(whole) = lookup.whole() {
                        return write(&whole.map_err(super::failed::thrown)?, depth, so_far);
                    }
                    return Err(IndexError::of(ErrorKind::UnsupportedOperationException, ""));
                }
                _ => {}
            }
            let Some(items) = items(value) else {
                return Err(unknown(value));
            };
            if matches!(&**object, Object::Array(Type::Num(Num::Byte), _)) {
                let bytes = items.iter().filter_map(|item| match item {
                    Value::Byte(byte) => Some(byte.cast_unsigned()),
                    _ => None,
                });
                let text = BASE64_STANDARD.encode(bytes.collect::<Vec<u8>>());
                return Ok(so_far.text(&text)?.into());
            }
            let items = items.iter().map(|item| write(item, depth + 1, so_far));
            serde_json::Value::Array(items.collect::<Result<_, _>>()?)
        }
    })
}

fn map(value: &Value, depth: usize, so_far: &mut Written) -> Result<serde_json::Value, IndexError> {
    let mut fields = serde_json::Map::new();
    for entry in entries(value) {
        let Value::Object(entry) = &entry else {
            continue;
        };
        let Object::Entry(key, held, _) = &**entry else {
            continue;
        };
        let name = match key {
            Value::Text(name) => so_far.text(name)?,
            Value::Null => {
                return Err(IndexError::illegal_argument("Field name cannot be null"));
            }
            key => return Err(super::failed::wrong_class(key, "java.lang.String")),
        };
        fields.insert(name, write(&held.borrow(), depth + 1, so_far)?);
    }
    Ok(fields.into())
}

/// A `BigInteger`: a number of its digits as long as JSON's have 64 bits here.
fn whole(number: &BigInt) -> serde_json::Value {
    number
        .to_i64()
        .map(Into::into)
        .or_else(|| number.to_u64().map(Into::into))
        .unwrap_or_else(|| decimal(number.to_f64().unwrap_or(f64::NAN)))
}

/// A number, or its name for one that JSON does not have.
fn decimal(number: f64) -> serde_json::Value {
    let name = if number.is_nan() {
        "NaN"
    } else if number > 0.0 {
        "Infinity"
    } else {
        "-Infinity"
    };
    serde_json::Number::from_f64(number).map_or_else(|| name.into(), Into::into)
}

fn unknown(value: &Value) -> IndexError {
    let class = class_of(value);
    let why = format!("cannot write xcontent for unknown value of type class {class}");
    IndexError::illegal_argument(why)
}
