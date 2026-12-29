//! Places in `ctx`, what a monitor's condition looks at: `ctx.results[0].hits.total.value`.

use serde_json::Value;

use super::eval::{Failure, Scope, Val};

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
    /// `.keySet()`, which has the size of its object and contains its names.
    Keys,
    /// `.values()`.
    Values,
    /// The entry that a loop is at, which is in so many others.
    Entry(usize),
    /// `[name]`, the name being the text at another place.
    By(Vec<Step>),
}

/// What is in `ctx` at the end of `steps`. A place that is not there is null, and so is everything below it.
///
/// # Errors
///
/// [`Failure::Empty`] for the first value of a field without any.
pub(super) fn read(scope: &Scope<'_>, steps: &[Step]) -> Result<Val, Failure> {
    let mut at = scope.ctx;
    for step in steps {
        let next = match (step, at) {
            (Step::Size, _) => return Ok(size(at).map_or(Val::Null, Val::Int)),
            (Step::IsEmpty, _) => {
                return Ok(size(at).map_or(Val::Null, |size| Val::Bool(size == 0)));
            }
            (Step::Contains(wanted), _) => return Ok(contains(at, wanted)),
            (Step::Equals(_), Value::Null) => return Ok(Val::Null),
            (Step::Equals(wanted), _) => return Ok(Val::Bool(at.as_str() == Some(wanted))),
            _ => next(scope, step, at)?,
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

/// The value at the end of `steps`, for a loop.
///
/// # Errors
///
/// As in [`read`].
pub(super) fn find<'a>(scope: &Scope<'a>, steps: &[Step]) -> Result<Option<&'a Value>, Failure> {
    let mut at = scope.ctx;
    for step in steps {
        let Some(next) = next(scope, step, at)? else {
            return Ok(None);
        };
        at = next;
    }
    Ok(Some(at))
}

/// The value that is one `step` from `at`. What only tells something about it leads nowhere.
fn next<'a>(scope: &Scope<'a>, step: &Step, at: &'a Value) -> Result<Option<&'a Value>, Failure> {
    Ok(match (step, at) {
        (Step::Key(name), _) => at.get(name),
        (Step::At(index), Value::Array(values)) => {
            let index = if *index < 0 {
                i64::try_from(values.len()).unwrap_or(i64::MAX) + index
            } else {
                *index
            };
            usize::try_from(index).ok().and_then(|at| values.get(at))
        }
        (Step::First, _) => Some(at.get(0).ok_or(Failure::Empty)?),
        (Step::Keys | Step::Values, _) => Some(at),
        (Step::Entry(depth), _) => scope.entry.and_then(|entry| entry.at(*depth)),
        (Step::By(steps), _) => match read(scope, steps)? {
            Val::Text(name) => at.get(&*name),
            Val::Null => None,
            _ => return Err(Failure::Type),
        },
        _ => None,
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
