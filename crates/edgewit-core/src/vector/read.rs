//! Vectors as documents and queries give them: a list of numbers, a number alone for one of a single dimension, or in a
//! document the numbers' bytes in base64.

use base64::{
    Engine,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use num_traits::AsPrimitive;
use serde_json::Value;

use super::DataType;
use crate::{decimal, document, error::IndexError, java_number, json_tree::token_of};

/// As Java's decoder: padding may be left out.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Why a value is no vector of its field.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub cause: Box<IndexError>,
    /// Where OpenSearch was when it gave up; `None` after the end of the list.
    pub shown: Option<String>,
}

impl Refusal {
    #[must_use]
    pub fn after(cause: IndexError) -> Self {
        Self {
            cause: cause.into(),
            shown: None,
        }
    }
}

/// The numbers of the vector `value` of the field at `path` in a document.
///
/// # Errors
///
/// For numbers that `data_type` does not hold, and for more or fewer of them than `dimension` asks for.
pub fn document(
    path: &str,
    (data_type, dimension): (DataType, usize),
    value: &Value,
) -> Result<Vec<f32>, Refusal> {
    let at = |cause: IndexError| Refusal {
        cause: cause.into(),
        shown: Some(document::preview(value)),
    };
    let (vector, is_list) = match value {
        Value::Array(items) => (numbers(data_type, items)?, true),
        Value::Number(_) => (numbers(data_type, std::slice::from_ref(value))?, true),
        Value::String(text) => (encoded(path, data_type, text).map_err(at)?, false),
        _ => (Vec::new(), false),
    };
    if vector.len() == data_type.length(dimension) {
        return Ok(vector);
    }
    let cause = IndexError::illegal_argument(if data_type == DataType::Binary {
        format!(
            "The dimension of the binary vector must be 8 times the length of the provided vector. Expected: {dimension}, \
             Given: {}",
            vector.len() * 8
        )
    } else {
        format!(
            "Vector dimension mismatch. Expected: {dimension}, Given: {}",
            vector.len()
        )
    });
    Err(if is_list {
        Refusal::after(cause)
    } else {
        at(cause)
    })
}

fn numbers(data_type: DataType, items: &[Value]) -> Result<Vec<f32>, Refusal> {
    let read = |item: &Value| {
        let read = number(item);
        let shown = || match (item, &read) {
            (Value::Number(_), Ok(read)) if read.is_infinite() => {
                let sign = if *read < 0.0 { "-" } else { "" };
                format!("{sign}Infinity")
            }
            _ => document::preview(item),
        };
        let checked = read.clone().and_then(|read| check(data_type, read));
        checked.map_err(|cause| Refusal {
            cause: cause.into(),
            shown: Some(shown()),
        })
    };
    items.iter().map(read).collect()
}

/// `item` as Java's parser reads a `float`.
///
/// # Errors
///
/// `number_format_exception` for a text that is no number, `illegal_argument_exception` for what is no text either.
pub fn number(item: &Value) -> Result<f32, IndexError> {
    match item {
        Value::Number(number) => Ok(number.as_f64().unwrap_or(f64::NAN).as_()),
        Value::String(text) => {
            java_number::parse_float(text).ok_or_else(|| IndexError::number_format(text))
        }
        _ => Err(IndexError::illegal_argument(format!(
            "Current token ({}) not numeric, cannot use numeric value accessors",
            token_of(item)
        ))),
    }
}

/// `number` as a vector of `data_type` holds it.
///
/// # Errors
///
/// OpenSearch's for one that it does not hold.
pub fn check(data_type: DataType, number: f32) -> Result<f32, IndexError> {
    let refused = |why: String| Err(IndexError::illegal_argument(why));
    if number.is_nan() {
        return refused("KNN vector values cannot be NaN".to_owned());
    }
    if number.is_infinite() {
        return refused("KNN vector values cannot be infinity".to_owned());
    }
    match data_type {
        DataType::Float => Ok(number),
        DataType::HalfFloat if number.abs() > 65504.0 => refused(
            "[data_type] field was set as HALF_FLOAT in index mapping. But, KNN vector values are not within in the \
             half_float range [-65504.000000, 65504.000000]"
                .to_owned(),
        ),
        DataType::HalfFloat => Ok(decimal::half(number).unwrap_or_default().as_()),
        DataType::Byte | DataType::Binary => {
            let what = if number.fract() != 0.0 {
                "floats instead of byte integers"
            } else if (-128.0..=127.0).contains(&number) {
                return Ok(number);
            } else {
                "not within in the byte range [-128, 127]"
            };
            refused(format!(
                "[data_type] field was set as [{}] in index mapping. But, KNN vector values are {what}",
                data_type.name()
            ))
        }
    }
}

/// The numbers whose bytes `text` has: `float`s with the lowest byte first, or whole ones of a byte each.
fn encoded(path: &str, data_type: DataType, text: &str) -> Result<Vec<f32>, IndexError> {
    let bytes = BASE64.decode(text).map_err(|why| {
        IndexError::illegal_argument(format!(
            "Invalid base64 encoding for vector field [{path}]: {why}"
        ))
    })?;
    if data_type.is_whole() {
        return Ok(bytes.iter().map(|byte| byte.cast_signed().into()).collect());
    }
    let (numbers, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        return Err(IndexError::illegal_argument(format!(
            "Base64 encoded vector for field [{path}] has invalid byte length [{}], must be a multiple of 4 (float size)",
            bytes.len()
        )));
    }
    let numbers = numbers.iter().map(|bytes| f32::from_le_bytes(*bytes));
    numbers.map(|number| check(data_type, number)).collect()
}

/// The bytes that `encoded` reads `vector` from.
#[must_use]
pub fn encode(data_type: DataType, vector: &[f32]) -> String {
    let bytes: Vec<u8> = if data_type.is_whole() {
        let whole = vector.iter().map(|number| AsPrimitive::<i8>::as_(*number));
        whole.map(i8::cast_unsigned).collect()
    } else {
        vector
            .iter()
            .flat_map(|number| number.to_le_bytes())
            .collect()
    };
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests;
