//! One value of a table.

use num_traits::AsPrimitive;
use serde_json::{Map, Value, json};

use super::class;
use crate::{Fault, parameters::token};

/// The types that a column may have.
pub const KINDS: [&str; 8] = [
    "STRING", "SHORT", "INTEGER", "LONG", "DOUBLE", "BOOLEAN", "FLOAT", "NULL",
];

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Bool(bool),
    Text(String),
    /// A whole number, with the type it was given as.
    Whole(&'static str, i64),
    /// Any other number, with its type.
    Number(&'static str, f64),
}

fn number(value: &Value) -> Result<f64, Fault> {
    match value {
        Value::Number(number) => Ok(number.as_f64().unwrap_or(f64::NAN)),
        Value::String(text) => text.trim().parse().map_err(|_| {
            let reason = format!("For input string: \"{text}\"");
            Fault::new(400, "number_format_exception", reason)
        }),
        other => Err(Fault::no_number(other)),
    }
}

impl Cell {
    /// A cell of `input_data`; none for one without a type that OpenSearch knows.
    pub(super) fn read(fields: &Map<String, Value>) -> Result<Option<Self>, Fault> {
        if fields.is_empty() {
            return Ok(None);
        }
        let Some(kind) = fields.get("column_type") else {
            let other = fields.keys().next().map_or("null", String::as_str);
            return Err(Fault::argument(format!(
                "wrong column type, expect column_type field but got {other}"
            )));
        };
        let kind = kind.as_str().unwrap_or_default();
        if kind == "NULL" {
            return Ok(Some(Self::Null));
        }
        let Some(value) = fields.get("value") else {
            let why = "wrong column value, expect value field but got null";
            return Err(Fault::argument(why));
        };
        let Some(kind) = KINDS.into_iter().find(|known| *known == kind) else {
            return Ok(None);
        };
        Ok(Some(match kind {
            "BOOLEAN" => Self::Bool(value.as_bool().ok_or_else(|| {
                let found = token(value);
                Fault::argument(format!("Current token ({found}) not of boolean type"))
            })?),
            "STRING" => Self::Text(match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            }),
            "DOUBLE" | "FLOAT" => Self::Number(kind, number(value)?),
            _ => Self::Whole(
                kind,
                match value.as_i64() {
                    Some(whole) => whole,
                    None => number(value)?.trunc().as_(),
                },
            ),
        }))
    }

    /// The cell for a field of a document.
    pub(super) fn of(value: &Value) -> Result<Self, Fault> {
        Ok(match value {
            Value::Null => Self::Null,
            Value::Bool(flag) => Self::Bool(*flag),
            Value::String(text) => Self::Text(text.clone()),
            Value::Number(number) if number.is_f64() => {
                Self::Number("DOUBLE", number.as_f64().unwrap_or(f64::NAN))
            }
            _ => {
                let whole = value
                    .as_i64()
                    .ok_or_else(|| Fault::argument(format!("unsupported type:{}", class(value))))?;
                let is_int = i32::try_from(whole).is_ok();
                Self::Whole(if is_int { "INTEGER" } else { "LONG" }, whole)
            }
        })
    }

    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Null => "NULL",
            Self::Bool(_) => "BOOLEAN",
            Self::Text(_) => "STRING",
            Self::Whole(kind, _) | Self::Number(kind, _) => kind,
        }
    }

    /// The text, which a label has to be.
    pub(crate) fn text(&self) -> Result<String, Fault> {
        match self {
            Self::Text(text) => Ok(text.clone()),
            _ => Err(Fault::new(
                500,
                "runtime_exception",
                "the value isn't String type",
            )),
        }
    }

    pub(super) fn number(&self) -> Result<f64, Fault> {
        match self {
            Self::Whole(_, whole) => Ok(whole.as_()),
            Self::Number(_, number) => Ok(*number),
            Self::Null | Self::Bool(_) | Self::Text(_) => Err(Fault::not_a_number()),
        }
    }

    /// The value alone.
    #[must_use]
    pub fn value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(flag) => json!(flag),
            Self::Text(text) => json!(text),
            Self::Whole(_, whole) => json!(whole),
            Self::Number(_, number) => json!(number),
        }
    }

    pub(super) fn show(&self) -> Value {
        let kind = self.kind();
        match self {
            Self::Null => json!({ "column_type": kind }),
            _ => json!({"column_type": kind, "value": self.value()}),
        }
    }
}
