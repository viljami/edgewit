//! OpenSearch's rules for a new index's name (spec §4, T-58), checked in OpenSearch's order with its messages
//! (`MetadataCreateIndexService.validateIndexName`).

use std::path::{Component, Path};

use crate::error::IndexError;

/// The characters OpenSearch never allows in a name, as its message lists them.
const INVALID_CHARS: [char; 10] = [' ', '"', '*', '\\', '<', '|', ',', '>', '/', '?'];
pub(crate) const INVALID_CHARS_LIST: &str = r#"[ , ", *, \, <, |, ,, >, /, ?]"#;

/// The longest name, in UTF-8 bytes.
const MAX_BYTES: usize = 255;

/// Checks `name` for `PUT /{index}`.
///
/// # Errors
///
/// `invalid_index_name_exception` naming the first rule `name` breaks.
pub fn validate(name: &str) -> Result<(), IndexError> {
    broken_rule(name).map_or(Ok(()), |why| Err(IndexError::invalid_new_name(name, &why)))
}

/// The first rule `name` breaks, in OpenSearch's words.
#[must_use]
pub fn broken_rule(name: &str) -> Option<String> {
    Some(if name.contains(INVALID_CHARS) {
        format!("must not contain the following characters {INVALID_CHARS_LIST}")
    } else if name.contains('#') {
        "must not contain '#'".to_owned()
    } else if name.contains(':') {
        "must not contain ':'".to_owned()
    } else if name.starts_with(['_', '-', '+']) {
        "must not start with '_', '-', or '+'".to_owned()
    } else if name.len() > MAX_BYTES {
        format!("index name is too long, ({} > {MAX_BYTES})", name.len())
    } else if name == "." || name == ".." {
        "must not be '.' or '..'".to_owned()
    } else if name.to_lowercase() != name {
        "must be lowercase".to_owned()
    } else {
        return None;
    })
}

/// Whether `name` is one plain directory name, so joining it stays inside its parent: no separator, root, `.` or
/// `..`. Names from request paths decode `%2F`, and uuids come from the cluster state, so every path built from one
/// goes through this check.
#[must_use]
pub fn is_plain_dir(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none()
        && !name.contains(['/', '\\'])
}

#[cfg(test)]
mod tests;
