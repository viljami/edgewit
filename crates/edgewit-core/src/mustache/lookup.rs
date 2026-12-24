//! What a name in a template stands for.

use std::borrow::Cow;

use serde_json::Value;

use crate::error::{ErrorKind, IndexError};

/// The value `name` has in the innermost of `scopes` that knows it; `.` is that scope itself. A name with dots is looked
/// for whole, then step by step.
///
/// # Errors
///
/// Java's own for a position that a list does not have.
pub(super) fn find<'a>(
    scopes: &[Cow<'a, Value>],
    name: &str,
) -> Result<Option<Cow<'a, Value>>, IndexError> {
    if name == "." {
        return Ok(scopes.last().cloned());
    }
    'scopes: for scope in scopes.iter().rev() {
        if let Some(value) = member(scope, name)? {
            return Ok(Some(value));
        }
        let mut value = scope.clone();
        let mut rest = name;
        while let Some((first, others)) = rest.split_once('.') {
            let Some(next) = member(&value, first)? else {
                continue 'scopes;
            };
            if next.is_null() {
                return Ok(None);
            }
            (value, rest) = (next, others);
        }
        if rest.len() < name.len() {
            return member(&value, rest);
        }
    }
    Ok(None)
}

/// A key of an object, a position or the `size` of a list, or what a Java string says of itself.
fn member<'a>(value: &Cow<'a, Value>, name: &str) -> Result<Option<Cow<'a, Value>>, IndexError> {
    let own = |value: Value| Ok(Some(Cow::Owned(value)));
    match value.as_ref() {
        Value::Array(items) if name == "size" => own(items.len().into()),
        Value::Array(items) => {
            let Ok(position) = name.parse::<i32>() else {
                return Ok(None);
            };
            let at = usize::try_from(position)
                .map_err(|_| IndexError::illegal_argument("position >= 0"))?;
            if at >= items.len() {
                return Err(IndexError::of(
                    ErrorKind::IndexOutOfBoundsException,
                    position.to_string(),
                ));
            }
            Ok(child(value, |list| list.get(at)).filter(|item| !item.is_null()))
        }
        Value::Object(_) => Ok(child(value, |map| map.get(name))),
        Value::String(text) => match name {
            "length" => own(text.encode_utf16().count().into()),
            "empty" | "isEmpty" => own(text.is_empty().into()),
            "blank" | "isBlank" => own(text.trim().is_empty().into()),
            "trim" | "strip" => own(text.trim().into()),
            "toLowerCase" => own(text.to_lowercase().into()),
            "toUpperCase" => own(text.to_uppercase().into()),
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

fn child<'a>(
    value: &Cow<'a, Value>,
    get: impl Fn(&Value) -> Option<&Value>,
) -> Option<Cow<'a, Value>> {
    match value {
        Cow::Borrowed(value) => get(value).map(Cow::Borrowed),
        Cow::Owned(value) => get(value).cloned().map(Cow::Owned),
    }
}
