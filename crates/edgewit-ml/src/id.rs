//! The ids of connectors and models.

use crate::Refusal;

/// Checks an id that a request names for a new `what`.
///
/// # Errors
///
/// It has other characters than letters, digits, `_` and `-`, or begins with `_` or `-`.
pub fn check(what: &str, id: &str) -> Result<(), Refusal> {
    let is_plain = |c: char| c.is_ascii_alphanumeric();
    let is_good =
        id.starts_with(is_plain) && id.chars().all(|c| is_plain(c) || matches!(c, '_' | '-'));
    if is_good {
        return Ok(());
    }
    Err(Refusal::bad(format!(
        "{what} id must contain only letters, digits, underscores, and hyphens, and must start with a letter or digit"
    )))
}
