//! An action line read as OpenSearch reads it: only its first field, in document order, counts.

use std::fmt;

use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;

/// What an action line holds.
#[derive(Debug, PartialEq)]
pub(super) enum ActionLine {
    /// An object: its first field.
    First(String, Value),
    /// An object with no fields.
    Empty,
    /// Not an object: OpenSearch's name for the token found.
    Other(&'static str),
}

impl<'de> Deserialize<'de> for ActionLine {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(LineVisitor)
    }
}

struct LineVisitor;

impl<'de> Visitor<'de> for LineVisitor {
    type Value = ActionLine;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ActionLine, A::Error> {
        let first = map.next_entry::<String, Value>()?;
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(first.map_or(ActionLine::Empty, |(name, value)| {
            ActionLine::First(name, value)
        }))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ActionLine, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(ActionLine::Other("START_ARRAY"))
    }

    fn visit_unit<E>(self) -> Result<ActionLine, E> {
        Ok(ActionLine::Other("VALUE_NULL"))
    }

    fn visit_bool<E>(self, _: bool) -> Result<ActionLine, E> {
        Ok(ActionLine::Other("VALUE_BOOLEAN"))
    }

    fn visit_i64<E>(self, _: i64) -> Result<ActionLine, E> {
        Ok(ActionLine::Other("VALUE_NUMBER"))
    }

    fn visit_u64<E>(self, _: u64) -> Result<ActionLine, E> {
        Ok(ActionLine::Other("VALUE_NUMBER"))
    }

    fn visit_f64<E>(self, _: f64) -> Result<ActionLine, E> {
        Ok(ActionLine::Other("VALUE_NUMBER"))
    }

    fn visit_str<E>(self, _: &str) -> Result<ActionLine, E> {
        Ok(ActionLine::Other("VALUE_STRING"))
    }
}
