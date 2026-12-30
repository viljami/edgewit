//! The values of a script on their way to another one, maybe on another node: what Java's stream of OpenSearch can take.

use edgewit_painless::{
    map::{Kept, Map},
    time::{Local, Time, Zone},
    types::{Num, Type},
    value::{MapKind, Object, Value, View, class_of, compare, items},
};
use num_bigint::BigInt;

use super::{failed, json::Written};
use crate::{
    breaker,
    error::{ErrorKind, IndexError},
};

/// A value that does not share anything with others.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Carried {
    Null,
    Bool(bool),
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Text(String),
    List(Vec<Self>),
    Array(Items, Vec<Self>),
    Map(Order, Vec<(String, Self)>),
    Set(Order, Vec<Self>),
    /// A date and time: the day, the nanoseconds in it, the seconds from UTC, and the name of the zone if it has one.
    Zoned(i64, i64, i32, Option<String>),
    /// A `java.util.Date`.
    Date(i64),
    /// The digits of a `BigInteger`.
    Big(String),
}

/// The type of what an array holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Items {
    Byte,
    Int,
    Long,
    Float,
    Double,
    Any,
}

/// How a map or a set keeps its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Order {
    Hashed,
    Linked,
    Sorted,
}

impl Order {
    const fn of(kept: Kept) -> Self {
        match kept {
            Kept::Hashed => Self::Hashed,
            Kept::Linked => Self::Linked,
            Kept::Sorted => Self::Sorted,
        }
    }

    const fn kinds(self) -> (MapKind, Kept) {
        match self {
            Self::Hashed => (MapKind::Hash, Kept::Hashed),
            Self::Linked => (MapKind::Linked, Kept::Linked),
            Self::Sorted => (MapKind::Tree, Kept::Sorted),
        }
    }
}

impl Items {
    fn of(of: &Type) -> Option<Self> {
        Some(match of {
            Type::Num(Num::Byte) => Self::Byte,
            Type::Num(Num::Int) => Self::Int,
            Type::Num(Num::Long) => Self::Long,
            Type::Num(Num::Float) => Self::Float,
            Type::Num(Num::Double) => Self::Double,
            Type::Num(Num::Short | Num::Char) | Type::Bool => return None,
            _ => Self::Any,
        })
    }

    const fn each(self) -> Type {
        match self {
            Self::Byte => Type::Num(Num::Byte),
            Self::Int => Type::Num(Num::Int),
            Self::Long => Type::Num(Num::Long),
            Self::Float => Type::Num(Num::Float),
            Self::Double => Type::Num(Num::Double),
            Self::Any => Type::Def,
        }
    }
}

/// Makes the error for a value of a class that cannot travel.
type Refuse<'a> = &'a dyn Fn(&str) -> String;

impl Carried {
    /// `value`, or the error that `refuse` makes for a class that OpenSearch cannot send.
    ///
    /// # Errors
    ///
    /// That 400 `illegal_argument_exception`, the same for more than a script may leave; 500 for a key of a map that is no
    /// text, as in OpenSearch.
    pub fn of(value: &Value, refuse: Refuse<'_>) -> Result<Self, IndexError> {
        let mut written = Written::default();
        let carried = carry(value, 0, &mut written, refuse);
        breaker::grew(written.bytes + written.values * size_of::<Self>());
        carried
    }

    /// The value for a script.
    #[must_use]
    pub fn into_value(self) -> Value {
        let each = |items: Vec<Self>| items.into_iter().map(Self::into_value).collect();
        match self {
            Self::Null => Value::Null,
            Self::Bool(flag) => Value::Bool(flag),
            Self::Byte(number) => Value::Byte(number),
            Self::Short(number) => Value::Short(number),
            Self::Int(number) => Value::Int(number),
            Self::Long(number) => Value::Long(number),
            Self::Float(number) => Value::Float(number),
            Self::Double(number) => Value::Double(number),
            Self::Text(text) => Value::text(text),
            Self::List(items) => Value::list(each(items)),
            Self::Array(of, items) => Value::array(of.each(), each(items)),
            Self::Map(order, entries) => {
                let (kind, kept) = order.kinds();
                let entries = entries
                    .into_iter()
                    .map(|(key, value)| (Value::text(key), value.into_value()));
                Value::map(kind, filled(kept, entries))
            }
            Self::Set(order, items) => {
                let (kind, kept) = order.kinds();
                let entries = items
                    .into_iter()
                    .map(|item| (item.into_value(), Value::Null));
                Value::set(kind, filled(kept, entries))
            }
            Self::Zoned(day, nanos, offset, name) => {
                let zone = name.map_or(Zone::Fixed(offset), |name| Zone::Named(name.into()));
                let time = Time::Zoned(Local { day, nanos }, offset, zone);
                Value::object(Object::Time(time))
            }
            Self::Date(millis) => Value::object(Object::Time(Time::Old(millis.into()))),
            Self::Big(digits) => {
                Value::object(Object::Big(digits.parse::<BigInt>().unwrap_or_default()))
            }
        }
    }
}

fn filled(kept: Kept, entries: impl ExactSizeIterator<Item = (Value, Value)>) -> Map {
    let mut map = Map::for_items(kept, entries.len());
    for (key, value) in entries {
        // They were compared where they come from.
        let _ = map.put(key, value, &mut compare);
    }
    map
}

fn carry(
    value: &Value,
    depth: usize,
    written: &mut Written,
    refuse: Refuse<'_>,
) -> Result<Carried, IndexError> {
    written.value(depth)?;
    let object = match value {
        Value::Null => return Ok(Carried::Null),
        Value::Bool(flag) => return Ok(Carried::Bool(*flag)),
        Value::Byte(number) => return Ok(Carried::Byte(*number)),
        Value::Short(number) => return Ok(Carried::Short(*number)),
        Value::Int(number) => return Ok(Carried::Int(*number)),
        Value::Long(number) => return Ok(Carried::Long(*number)),
        Value::Float(number) => return Ok(Carried::Float(*number)),
        Value::Double(number) => return Ok(Carried::Double(*number)),
        Value::Text(text) => return written.text(text).map(Carried::Text),
        Value::Char(_) => None,
        Value::Object(object) => Some(&**object),
    };
    let refused = || Err(IndexError::illegal_argument(refuse(&class_of(value))));
    let mut each = |of: &Value| -> Result<Vec<Carried>, IndexError> {
        let items = items(of).unwrap_or_default();
        let items = items
            .iter()
            .map(|item| carry(item, depth + 1, written, refuse));
        items.collect()
    };
    Ok(match object {
        Some(Object::List(..)) => Carried::List(each(value)?),
        Some(Object::Stored(list)) => Carried::List(each(list)?),
        Some(Object::Array(of, _)) => match Items::of(of) {
            Some(of) => Carried::Array(of, each(value)?),
            None => return refused(),
        },
        Some(Object::Set(_, map)) => {
            let order = Order::of(map.borrow().kept());
            Carried::Set(order, each(value)?)
        }
        Some(Object::View(View::Keys, _)) => Carried::Set(Order::Linked, each(value)?),
        Some(Object::Map(_, map)) => {
            let map = map.borrow();
            let mut entries = Vec::with_capacity(map.len());
            for entry in map.entries() {
                let key = match &entry.key {
                    Value::Text(key) => written.text(key)?,
                    Value::Null => {
                        let why = "Cannot invoke \"String.length()\" because \"str\" is null";
                        return Err(IndexError::of(ErrorKind::NullPointerException, why));
                    }
                    key => return Err(failed::wrong_class(key, "java.lang.String")),
                };
                entries.push((key, carry(&entry.value, depth + 1, written, refuse)?));
            }
            Carried::Map(Order::of(map.kept()), entries)
        }
        Some(Object::Big(number)) => Carried::Big(written.text(&number.to_string())?),
        Some(Object::Bytes(bytes)) => {
            written.bytes = written
                .bytes
                .saturating_add(bytes.len() * size_of::<Carried>());
            let bytes = bytes.iter().map(|byte| Carried::Byte(byte.cast_signed()));
            Carried::Array(Items::Byte, bytes.collect())
        }
        Some(Object::Time(Time::Old(millis))) => Carried::Date(millis.get()),
        Some(Object::Time(Time::Zoned(local, offset, zone))) => {
            let name = match zone {
                Zone::Fixed(_) => None,
                Zone::Named(name) => Some(name.to_string()),
            };
            Carried::Zoned(local.day, local.nanos, *offset, name)
        }
        _ => return refused(),
    })
}

#[cfg(test)]
mod tests;
