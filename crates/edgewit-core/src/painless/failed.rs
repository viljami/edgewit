//! The errors of scripts, as OpenSearch reports them.

use std::borrow::Cow;

use edgewit_painless::{
    Report,
    fault::{Fault, HOLDS_ITSELF},
    value::{Value, class_of, wrong_class as cast},
};
use serde_json::json;

use super::PAINLESS;
use crate::error::{ErrorKind, IndexError, Thrown};

/// The `script_exception` of a script that is called `name`.
pub(super) fn script(report: Report, name: &str) -> IndexError {
    if report.fault.why.as_deref() == Some(HOLDS_ITSELF) {
        return IndexError::illegal_argument(HOLDS_ITSELF);
    }
    let (reason, name) = if report.is_compile {
        ("compile error", Cow::Borrowed(name))
    } else {
        ("runtime error", short(name))
    };
    let mut error = IndexError::of(ErrorKind::ScriptException, reason)
        .with_metadata("script_stack", json!(report.stack).to_string())
        .with_metadata("script", &*name)
        .with_metadata("lang", PAINLESS);
    if let Some(at) = report.position {
        let position = json!({"offset": at.offset, "start": at.start, "end": at.end});
        error = error.with_metadata("position", position.to_string());
    }
    error.with_caused_by(thrown(report.fault))
}

/// How many UTF-16 units of the name of a script errors have.
const LONGEST: usize = 256;

/// The first line of `name`, and no more than [`LONGEST`] of it.
fn short(name: &str) -> Cow<'_, str> {
    let mut left = LONGEST;
    let is_over = |(_, letter): &(usize, char)| {
        let fits = *letter != '\n' && letter.len_utf16() <= left;
        left = left.saturating_sub(letter.len_utf16());
        !fits
    };
    let end = name.char_indices().find(is_over);
    end.map_or(Cow::Borrowed(name), |(end, _)| {
        format!("{} ...", &name[..end]).into()
    })
}

/// An error on its own, as Java throws it.
pub(super) fn thrown(fault: Fault) -> IndexError {
    IndexError::of(
        ErrorKind::Thrown(Thrown::of(fault.class)),
        fault.why.unwrap_or_default(),
    )
}

/// The error for a value that must be of the Java class `to`.
pub(crate) fn wrong_class(value: &Value, to: &str) -> IndexError {
    thrown(cast(&class_of(value), to))
}
