//! The `format` parameter of a `date` field.

use serde_json::Value;

use super::DEFAULT_DATE_FORMAT;
use crate::{
    date_format::{self, FormatError},
    error::IndexError,
};

/// A date `format`: built-in names and Java patterns joined with `||` ([`date_format::check`]). The default is
/// stored as `None`, so GET leaves it out.
pub(super) fn format(field: &str, value: &Value) -> Result<Option<String>, IndexError> {
    let format = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    date_format::check(&format).map_err(|error| match error {
        FormatError::Invalid(reason) => IndexError::illegal_argument(format!(
            "Error parsing [format] on field [{field}]: {reason}"
        )),
        FormatError::Unsupported => IndexError::mapper_parsing(format!(
            "date format [{format}] on field [{field}] is not supported by Edgewit"
        )),
    })?;
    Ok((format != DEFAULT_DATE_FORMAT).then_some(format))
}
