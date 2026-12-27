//! The values that the keys of a search body take, where these are the body's own and not those of a query or an aggregation.

use std::{sync::Arc, time::Duration};

use super::unknown_key;
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node, Pos},
    search::given,
    units,
};

/// Refuses `script_fields`, unless it names none.
pub(super) fn no_scripts(field: &Field) -> Result<(), IndexError> {
    match field.value.fields() {
        Some([]) => Ok(()),
        Some(_) => Err(IndexError::parsing(
            "[script_fields] is not supported: Edgewit runs no scripts",
            field.pos,
        )),
        None => Err(unknown_key(field)),
    }
}

/// Refuses fields that `derived` defines by scripts.
pub(super) fn no_derived(field: &Field) -> Result<(), IndexError> {
    match field.value.fields() {
        Some([]) => Ok(()),
        Some(_) => Err(IndexError::parsing(
            "[derived] is not supported: Edgewit runs no scripts",
            field.pos,
        )),
        None => Err(unknown_key(field)),
    }
}

/// The groups in `field`, a list of texts.
pub(super) fn stats(field: &Field) -> Result<Arc<[String]>, IndexError> {
    let Kind::Array(items) = &field.value.kind else {
        return Err(unknown_key(field));
    };
    let name = |item: &Node| {
        if let Kind::String(name) = &item.kind {
            return Ok(name.clone());
        }
        let found = item.token();
        let reason = format!("Expected [VALUE_STRING] in [stats] but found [{found}]");
        Err(IndexError::parsing(reason, item.pos))
    };
    items.iter().map(name).collect()
}

/// The names in `stored_fields`, one or a list.
pub(super) fn names(field: &Field) -> Result<Vec<String>, IndexError> {
    match &field.value.kind {
        Kind::Null | Kind::Object(_) => Err(unknown_key(field)),
        Kind::String(name) => Ok(vec![name.clone()]),
        Kind::Array(items) => items.iter().map(name).collect(),
        _ => {
            let why = format!(
                "Expected [VALUE_STRING] or [START_ARRAY] in [{}] but found [{}]",
                field.name,
                field.value.token()
            );
            Err(IndexError::parsing(why, field.value.pos))
        }
    }
}

fn name(item: &Node) -> Result<String, IndexError> {
    match item.kind {
        Kind::Null | Kind::Object(_) | Kind::Array(_) => {
            let Pos { line, col } = item.pos;
            let why = format!("Can't get text on a {} at {line}:{col}", item.token());
            Err(IndexError::of(ErrorKind::IllegalStateException, why))
        }
        _ => Ok(item.as_text()),
    }
}

/// Whether `stored_fields` is `_none_`, alone.
pub(super) fn no_stored_fields(names: &[String]) -> Result<bool, IndexError> {
    let none = names.iter().any(|name| name == "_none_");
    if none && names.len() > 1 {
        return Err(IndexError::illegal_argument(
            "cannot combine _none_ with other fields",
        ));
    }
    Ok(none)
}

/// Refuses `field` unless its value is one, and no object, list or `null`.
pub(in crate::search) fn one_value(field: &Field) -> Result<&Node, IndexError> {
    match field.value.kind {
        Kind::Null | Kind::Object(_) | Kind::Array(_) => Err(unknown_key(field)),
        _ => Ok(&field.value),
    }
}

/// `true` or `false`, or a text that says so.
pub(in crate::search) fn flag(field: &Field) -> Result<bool, IndexError> {
    given::flag(one_value(field)?)
}

/// `from` or `size`.
pub(super) fn count_of(field: &Field) -> Result<u64, IndexError> {
    let number = given::int(one_value(field)?)?;
    not_negative(&field.name, number.into())
}

pub(super) fn not_negative(name: &str, number: i64) -> Result<u64, IndexError> {
    u64::try_from(number).map_err(|_| {
        let why = format!("[{name}] parameter cannot be negative, found [{number}]");
        IndexError::illegal_argument(why)
    })
}

/// `track_total_hits`: a flag, or up to how many hits are counted. -1 counts none.
pub(super) fn tracked(field: &Field) -> Result<Option<u64>, IndexError> {
    let value = one_value(field)?;
    match (&value.kind, value.as_text().as_str()) {
        (Kind::Bool(_) | Kind::String(_), "true") => return Ok(Some(u64::MAX)),
        (Kind::Bool(_) | Kind::String(_), "false") => return Ok(None),
        _ => {}
    }
    match given::int(value)? {
        -1 => Ok(None),
        limit => u64::try_from(limit).map(Some).map_err(|_| {
            IndexError::illegal_argument(format!(
                "[track_total_hits] parameter must be positive or equals to -1, got {limit}"
            ))
        }),
    }
}

/// A time value, for which a number or boolean is read as its text.
pub(super) fn timeout(field: &Field) -> Result<Duration, IndexError> {
    let text = match &field.value.kind {
        Kind::Null | Kind::Object(_) | Kind::Array(_) => return Err(unknown_key(field)),
        Kind::String(text) => text.clone(),
        _ => field.value.to_value().to_string(),
    };
    Ok(units::time_value(&field.name, &text)?.unwrap_or(Duration::MAX))
}

#[cfg(test)]
mod tests;
