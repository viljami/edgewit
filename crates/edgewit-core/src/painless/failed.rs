//! The errors of scripts, as OpenSearch reports them.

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
    let reason = if report.is_compile {
        "compile error"
    } else {
        "runtime error"
    };
    let mut error = IndexError::of(ErrorKind::ScriptException, reason)
        .with_metadata("script_stack", json!(report.stack).to_string())
        .with_metadata("script", name)
        .with_metadata("lang", PAINLESS);
    if let Some(at) = report.position {
        let position = json!({"offset": at.offset, "start": at.start, "end": at.end});
        error = error.with_metadata("position", position.to_string());
    }
    error.with_caused_by(thrown(report.fault))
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
