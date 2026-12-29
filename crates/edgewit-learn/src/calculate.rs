//! The smallest algorithm of ML Commons, which shows how one is run: the sum, the largest or the smallest of some numbers.

use serde_json::Value;

use crate::{
    Fault,
    parameters::{self, number},
};

/// What a request asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    operation: String,
    numbers: Vec<f64>,
}

impl Request {
    /// Reads the body of a request.
    ///
    /// # Errors
    ///
    /// It names no operation or has no numbers.
    pub fn read(body: &Value) -> Result<Self, Fault> {
        let fields = parameters::read(Some(body))?;
        let numbers = match fields.and_then(|fields| fields.get("input_data")) {
            None => Vec::new(),
            Some(Value::Array(items)) => items.iter().map(number).collect::<Result<_, _>>()?,
            Some(other) => return Err(Fault::token("START_ARRAY", other)),
        };
        let operation = parameters::text(fields, "operation")
            .ok_or_else(|| Fault::argument("wrong operation"))?;
        if numbers.is_empty() {
            return Err(Fault::argument("empty input data"));
        }
        Ok(Self { operation, numbers })
    }

    /// The result.
    ///
    /// # Errors
    ///
    /// There is no such operation.
    pub fn run(&self) -> Result<f64, Fault> {
        let numbers = self.numbers.iter().copied();
        let found = match self.operation.as_str() {
            "sum" => Some(numbers.sum()),
            "max" => numbers.max_by(f64::total_cmp),
            "min" => numbers.min_by(f64::total_cmp),
            _ => None,
        };
        found.ok_or_else(|| Fault::argument("can't support this operation"))
    }
}

#[cfg(test)]
mod tests;
