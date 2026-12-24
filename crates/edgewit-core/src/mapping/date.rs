//! The parameters `format` and `locale` of a `date` field.

use serde_json::Value;

use super::{DEFAULT_DATE_FORMAT, FieldType, Options};
use crate::{
    date_format::{self, FormatError},
    error::IndexError,
    java_time,
    mapping::params,
};

const LOCALE: &str = "locale";

/// A date `format`: built-in names and Java patterns joined with `||` ([`date_format::check`]). The default is
/// stored as `None`, so GET leaves it out. The error for one that is not valid starts with `named`.
pub(super) fn format(
    field: &str,
    named: &str,
    value: &Value,
) -> Result<Option<String>, IndexError> {
    let format = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    date_format::check(&format).map_err(|error| match error {
        FormatError::Invalid(reason) => IndexError::illegal_argument(format!("{named}{reason}")),
        FormatError::Unsupported => IndexError::mapper_parsing(format!(
            "date format [{format}] on field [{field}] is not supported by Edgewit"
        )),
    })?;
    Ok((format != DEFAULT_DATE_FORMAT).then_some(format))
}

/// Reads the `locale` of the date at `path` into `options`: the language of its months, weekdays and day halves, and
/// whose weeks it counts. The root, which is the default, is left out.
pub(super) fn locale(options: &mut Options, path: &str, value: &Value) -> Result<bool, IndexError> {
    let tag = java_time::tag(&params::text(value)).map_err(IndexError::illegal_argument)?;
    if !tag.is_empty() {
        options
            .entry(path.to_owned())
            .or_default()
            .insert(LOCALE.to_owned(), tag.into());
    }
    Ok(true)
}

/// Reads `format` or `locale` of the field `name`, a range of something else than dates: it has no format, and OpenSearch
/// reads the locale and forgets it.
pub(super) fn of_no_date(name: &str, param: &str, value: &Value) -> Result<bool, IndexError> {
    if param == LOCALE {
        java_time::tag(&params::text(value)).map_err(IndexError::illegal_argument)?;
        return Ok(true);
    }
    Err(IndexError::illegal_argument(format!(
        "field [{name}] of type [range] should not define a dateTimeFormatter unless it is a DATE type"
    )))
}

/// Adds the `locale` in `options` to the format of the date at `path`, which reads and writes with it.
pub(super) fn settle(field: &mut FieldType, path: &str, options: &Options) {
    let format = match field {
        FieldType::Range(ends) => return settle(ends, path, options),
        FieldType::Date(format) | FieldType::DateNanos(format) => format,
        _ => return,
    };
    let given = options.get(path).and_then(|options| options.get(LOCALE));
    if let Some(tag) = given.and_then(Value::as_str) {
        let own = format.as_deref().unwrap_or(DEFAULT_DATE_FORMAT);
        *format = Some(date_format::with_locale(own, tag));
    }
}

/// The `format` and the `locale` of a date, as an error for a change shows them.
pub(super) fn shown(format: Option<&str>) -> [(&'static str, String); 2] {
    let (tag, format) = date_format::split_locale(format.unwrap_or(DEFAULT_DATE_FORMAT));
    [("format", format.to_owned()), (LOCALE, tag.to_owned())]
}

#[cfg(test)]
mod tests;
