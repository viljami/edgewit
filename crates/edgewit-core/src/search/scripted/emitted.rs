//! The values that the script of a `derived` field gives for a document, by `emit` (ADR 0503).

use edgewit_painless::{
    fault::{Fault, thrown},
    value::{Object, Value, show},
};

/// How many bytes the values of a document may take.
const MOST: usize = 1 << 20;

#[derive(Debug, Default)]
pub(super) struct Emitted {
    pub(super) values: Vec<Value>,
    bytes: usize,
}

impl Emitted {
    /// Adds what `emit` was given: a value, or the latitude and longitude of a point.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value of another class, and for too many.
    pub(super) fn add(&mut self, of: &[Value]) -> Result<(), Fault> {
        let value = match of {
            [value] => value.clone(),
            [lat, lon] => {
                let of = |of: &Value| of.as_double().unwrap_or_default();
                Value::object(Object::Point(of(lat), of(lon)))
            }
            _ => return Ok(()),
        };
        self.bytes += match &value {
            Value::Null => 0,
            Value::Text(text) => text.len(),
            Value::Int(_) | Value::Float(_) => 4,
            Value::Long(_) | Value::Double(_) => 8,
            Value::Bool(_) => 1,
            _ if of.len() == 2 => 16,
            other => {
                let shown = show(other);
                let why = format!("Unsupported object type passed in emit() - {shown}");
                return Err(thrown("IllegalArgumentException", why));
            }
        };
        if self.bytes > MOST {
            let why = "Exceeded maximum allowed byte size for emitted values";
            return Err(thrown("IllegalStateException", why));
        }
        self.values.push(value);
        Ok(())
    }
}
