//! Places in `ctx`, what a monitor's condition looks at: `ctx.results[0].hits.total.value`.

use serde_json::Value;

use super::eval::{Failure, Val};

/// One step of the way into `ctx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `.name`, `['name']` or `.get('name')`.
    Key(String),
    /// `[0]` or `.get(0)`; from the end when it is negative, as in Painless.
    At(i64),
    /// `.value` of a field: the first of its values, which must be there.
    First,
    /// `.size()`, `.length()` or `.length`.
    Size,
    /// `.isEmpty()`.
    IsEmpty,
    /// `.containsKey('name')`, or `.contains('value')` of a list or a text.
    Contains(String),
    /// `.equals('text')`.
    Equals(String),
}

/// What is in `ctx` at the end of `steps`. A place that is not there is null, and so is everything below it.
///
/// # Errors
///
/// [`Failure::Empty`] for the first value of a field without any.
pub(super) fn read(ctx: &Value, steps: &[Step]) -> Result<Val, Failure> {
    let mut at = ctx;
    for step in steps {
        let next = match (step, at) {
            (Step::Key(name), _) => at.get(name),
            (Step::At(index), Value::Array(values)) => {
                let index = if *index < 0 {
                    i64::try_from(values.len()).unwrap_or(i64::MAX) + index
                } else {
                    *index
                };
                usize::try_from(index).ok().and_then(|at| values.get(at))
            }
            (Step::At(_), _) => None,
            (Step::First, _) => Some(at.get(0).ok_or(Failure::Empty)?),
            (Step::Size, _) => return Ok(size(at).map_or(Val::Null, Val::Int)),
            (Step::IsEmpty, _) => {
                return Ok(size(at).map_or(Val::Null, |size| Val::Bool(size == 0)));
            }
            (Step::Contains(wanted), _) => return Ok(contains(at, wanted)),
            (Step::Equals(_), Value::Null) => return Ok(Val::Null),
            (Step::Equals(wanted), _) => return Ok(Val::Bool(at.as_str() == Some(wanted))),
        };
        let Some(next) = next else {
            return Ok(Val::Null);
        };
        at = next;
    }
    Ok(match at {
        Value::Null => Val::Null,
        Value::Bool(value) => Val::Bool(*value),
        Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(whole), _) => Val::Int(whole),
            (None, Some(number)) => Val::Num(number),
            (None, None) => Val::Null,
        },
        Value::String(text) => Val::Text(text.as_str().into()),
        Value::Array(_) | Value::Object(_) => Val::Whole,
    })
}

/// How many entries or UTF-16 units `value` has.
fn size(value: &Value) -> Option<i64> {
    let size = match value {
        Value::Array(values) => values.len(),
        Value::Object(fields) => fields.len(),
        Value::String(text) => text.encode_utf16().count(),
        _ => return None,
    };
    i64::try_from(size).ok()
}

fn contains(value: &Value, wanted: &str) -> Val {
    match value {
        Value::Array(values) => {
            Val::Bool(values.iter().any(|value| value.as_str() == Some(wanted)))
        }
        Value::Object(fields) => Val::Bool(fields.contains_key(wanted)),
        Value::String(text) => Val::Bool(text.contains(wanted)),
        _ => Val::Null,
    }
}
