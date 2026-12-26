//! What a processor reads out of the answer of `_predict`.

use edgewit_ml::jsonpath::Path;
use serde_json::{Map, Value};

use super::runtime;
use crate::{error::IndexError, java_number, search::sort::score_value};

const MEAN: &str = ".meanPooling()";
const MAX: &str = ".maxPooling()";

/// `part` of `answer`, or all of it, made one vector of when the name of the part ends with that. The path of the part
/// begins at the whole answer when it `is_full`, and else at what the model server said. One that leads nowhere gives
/// what it begins at when that `is_ignored`.
///
/// # Errors
///
/// OpenSearch's `runtime_exception` for a part that is not there, and its `illegal_argument_exception` for one that is no
/// list of vectors.
pub fn read(
    answer: &Value,
    part: Option<&str>,
    (is_full, is_ignored): (bool, bool),
) -> Result<Value, IndexError> {
    let (base, pooling) = match part {
        Some(part) => match (part.strip_suffix(MEAN), part.strip_suffix(MAX)) {
            (Some(base), _) => (Some(base), Some(Pooling::Mean)),
            (_, Some(base)) => (Some(base), Some(Pooling::Max)),
            _ => (Some(part), None),
        },
        None => (None, None),
    };
    let found = if is_full {
        in_all(answer, base, is_ignored)
    } else {
        in_output(answer, base, is_ignored)
    };
    let found = found.map_err(|why| runtime(format!("An unexpected error occurred: {why}")))?;
    match pooling {
        Some(pooling) => pooling.pool(&found),
        None => Ok(found),
    }
}

/// The part at `path` of the whole `answer`, in which every number is a `double`.
fn in_all(answer: &Value, path: Option<&str>, is_ignored: bool) -> Result<Value, String> {
    let all = doubles(answer);
    let Some(path) = path else {
        return Ok(all);
    };
    let found = Path::parse(path).ok().and_then(|path| path.read(&all));
    match found.filter(|found| !found.is_null()) {
        Some(found) => Ok(found),
        None if is_ignored => Ok(all),
        None => Err(format!(
            "model inference output cannot find such json path: {path}"
        )),
    }
}

fn doubles(value: &Value) -> Value {
    match value {
        Value::Number(number) => number.as_f64().map_or(Value::Null, Value::from),
        Value::Array(values) => values.iter().map(doubles).collect(),
        Value::Object(fields) => {
            let fields = fields.iter();
            fields
                .map(|(name, value)| (name.clone(), doubles(value)))
                .collect()
        }
        other => other.clone(),
    }
}

/// The part `name` of what the model server said: of each tensor, when there are several.
fn in_output(answer: &Value, name: Option<&str>, is_ignored: bool) -> Result<Value, String> {
    let output = answer
        .pointer("/inference_results/0")
        .ok_or("Model outputs are null or empty.")?;
    let tensors = output.get("output").and_then(Value::as_array);
    match tensors.map_or(&[][..], Vec::as_slice) {
        [] => Err("Output tensors are null or empty.".to_owned()),
        [tensor] => in_tensor(tensor, name, is_ignored),
        tensors => {
            let parts = tensors
                .iter()
                .map(|tensor| in_tensor(tensor, name, is_ignored));
            parts
                .collect::<Result<_, _>>()
                .map_err(|why| format!("Error accessing tensor data: {why}"))
        }
    }
}

fn in_tensor(tensor: &Value, name: Option<&str>, is_ignored: bool) -> Result<Value, String> {
    match tensor.get("dataAsMap") {
        Some(Value::Object(fields)) => in_fields(fields, name, is_ignored),
        _ => data(tensor),
    }
}

fn in_fields(
    fields: &Map<String, Value>,
    name: Option<&str>,
    is_ignored: bool,
) -> Result<Value, String> {
    let all = || Value::Object(fields.clone());
    let Some(name) = name else {
        return Ok(all());
    };
    if let Some(value) = fields.get(name) {
        return Ok(value.clone());
    }
    let path = Path::parse(name).ok();
    match path.and_then(|path| path.read(&all())) {
        Some(found) => Ok(found),
        None if is_ignored => Ok(all()),
        None => Err(format!(
            "model inference output cannot find field name: {name}"
        )),
    }
}

/// The numbers of `tensor` as those of its type.
fn data(tensor: &Value) -> Result<Value, String> {
    let kind = tensor["data_type"].as_str().unwrap_or_default();
    let numbers = tensor["data"].as_array();
    let numbers = numbers.ok_or("unsupported data type in prediction data.")?;
    let as_kind: fn(&Value) -> Value = match kind {
        "FLOAT16" | "FLOAT32" | "FLOAT64" => |number| score_value(float(number)),
        "BOOLEAN" => |number| number.as_f64().is_some_and(|number| number != 0.0).into(),
        "STRING" => |text| super::text(text).into(),
        _ => Value::clone,
    };
    Ok(numbers.iter().map(as_kind).collect())
}

/// `number` as Java's `floatValue` has it; 0 for what is none.
fn float(number: &Value) -> f32 {
    let float = number
        .is_number()
        .then(|| java_number::parse_float(&number.to_string()));
    float.flatten().unwrap_or_default()
}

/// How several vectors become one.
#[derive(Debug, Clone, Copy)]
enum Pooling {
    Mean,
    Max,
}

impl Pooling {
    fn pool(self, value: &Value) -> Result<Value, IndexError> {
        let refused = |reason: String| Err(IndexError::illegal_argument(reason));
        let Value::Array(vectors) = value else {
            return refused(format!("{self:?} pooling requires a list input"));
        };
        let Some(Value::Array(first)) = vectors.first() else {
            return refused(format!("{self:?} pooling requires nested array structure"));
        };
        let start = match self {
            Self::Mean => 0.0,
            Self::Max => f32::NEG_INFINITY,
        };
        let mut pooled = vec![start; first.len()];
        let mut count = 0.0;
        for vector in vectors {
            let Value::Array(vector) = vector else {
                return refused("All elements must be vectors (lists)".to_owned());
            };
            if vector.len() != pooled.len() {
                return refused("All vectors must have the same dimension".to_owned());
            }
            count += 1.0;
            for (pooled, number) in pooled.iter_mut().zip(vector) {
                match self {
                    Self::Mean => *pooled += float(number),
                    Self::Max if number.is_number() => *pooled = pooled.max(float(number)),
                    Self::Max => {}
                }
            }
        }
        if let Self::Mean = self {
            for sum in &mut pooled {
                *sum /= count;
            }
        }
        Ok(pooled.into_iter().map(score_value).collect())
    }
}

#[cfg(test)]
mod tests;
