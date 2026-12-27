//! The ids of connectors and models.

use crate::Refusal;

/// The most bytes that an id has.
const LONGEST: usize = 256;

/// Checks an id that a request names for a new `what`.
///
/// # Errors
///
/// It has other characters than letters, digits, `_` and `-`, begins with `_` or `-`, or is too long.
pub fn check(what: &str, id: &str) -> Result<(), Refusal> {
    // It cannot begin with one of the other two, as the second check says.
    let is_good = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let why = if id.trim().is_empty() {
        "is invalid".to_owned()
    } else if let Some(first) = ['_', '-'].into_iter().find(|first| id.starts_with(*first)) {
        format!("must not start with '{first}'")
    } else if id.len() > LONGEST {
        format!("is too long, max length is {LONGEST}")
    } else if !id.chars().all(is_good) {
        "must contain only letters, digits, underscores, and hyphens, and must start with a letter or digit".to_owned()
    } else {
        return Ok(());
    };
    Err(Refusal::bad(format!("{what} id {why}")))
}

#[cfg(test)]
mod tests;
