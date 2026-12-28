//! A JSON document whose fields keep their order.

use std::fmt::{self, Display, Formatter};

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Number, Value};

use crate::aggs::render::java_double;

#[derive(Debug, Clone, PartialEq)]
pub enum Doc {
    Null,
    Flag(bool),
    Number(Number),
    Text(String),
    List(Vec<Doc>),
    Map(Vec<(String, Doc)>),
}

impl Doc {
    /// The first JSON value of `text`, whatever follows it.
    pub fn read(text: &str) -> Option<Self> {
        let mut values = serde_json::Deserializer::from_str(text).into_iter();
        values.next()?.ok()
    }

    /// The JSON value that is all of `text`, or what is wrong with it.
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// The JSON value that is all of `text`.
    pub fn whole(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    /// The document with every number as a fraction: `2.0` for `2`.
    pub fn with_fractions(self) -> Self {
        match self {
            Self::Number(number) => {
                let number = number.as_f64().and_then(Number::from_f64);
                number.map_or(Self::Null, Self::Number)
            }
            Self::List(items) => Self::List(items.into_iter().map(Self::with_fractions).collect()),
            Self::Map(fields) => {
                let fields = fields.into_iter();
                Self::Map(
                    fields
                        .map(|(name, value)| (name, value.with_fractions()))
                        .collect(),
                )
            }
            other => other,
        }
    }
}

impl Display for Doc {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Flag(value) => value.fmt(f),
            Self::Number(number) => match number.as_f64().filter(|_| number.is_f64()) {
                Some(real) => f.write_str(&java_double(real)),
                None => number.fmt(f),
            },
            Self::Text(text) => Value::from(text.as_str()).fmt(f),
            Self::List(items) => {
                f.write_str("[")?;
                for (at, item) in items.iter().enumerate() {
                    f.write_str(if at > 0 { "," } else { "" })?;
                    item.fmt(f)?;
                }
                f.write_str("]")
            }
            Self::Map(fields) => {
                f.write_str("{")?;
                for (at, (name, value)) in fields.iter().enumerate() {
                    f.write_str(if at > 0 { "," } else { "" })?;
                    write!(f, "{}:{value}", Value::from(name.as_str()))?;
                }
                f.write_str("}")
            }
        }
    }
}

impl<'de> Deserialize<'de> for Doc {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Reader)
    }
}

struct Reader;

impl<'de> Visitor<'de> for Reader {
    type Value = Doc;

    fn expecting(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Doc, E> {
        Ok(Doc::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Doc, E> {
        Ok(Doc::Flag(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Doc, E> {
        Ok(Doc::Number(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Doc, E> {
        Ok(Doc::Number(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Doc, E> {
        Ok(Number::from_f64(value).map_or(Doc::Null, Doc::Number))
    }

    fn visit_str<E>(self, value: &str) -> Result<Doc, E> {
        Ok(Doc::Text(value.to_owned()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Doc, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Doc::List(items))
    }

    /// Of a name given twice the last value counts, in the place of the first.
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Doc, A::Error> {
        let mut fields: Vec<(String, Doc)> = Vec::new();
        let mut places = std::collections::HashMap::new();
        while let Some((name, value)) = map.next_entry::<String, Doc>()? {
            if let Some(at) = places.get(&name) {
                let known: &mut (String, Doc) = &mut fields[*at];
                known.1 = value;
            } else {
                places.insert(name.clone(), fields.len());
                fields.push((name, value));
            }
        }
        Ok(Doc::Map(fields))
    }
}

#[cfg(test)]
mod tests;
