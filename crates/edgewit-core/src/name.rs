//! OpenSearch's rules for a new index's name (spec §4, T-58), checked in OpenSearch's order with its messages
//! (`MetadataCreateIndexService.validateIndexName`).

use crate::error::IndexError;

/// The characters OpenSearch never allows in a name, as its message lists them.
const INVALID_CHARS: [char; 10] = [' ', '"', '*', '\\', '<', '|', ',', '>', '/', '?'];
const INVALID_CHARS_LIST: &str = r#"[ , ", *, \, <, |, ,, >, /, ?]"#;

/// The longest name, in UTF-8 bytes.
const MAX_BYTES: usize = 255;

/// Checks `name` for `PUT /{index}`.
///
/// # Errors
///
/// `invalid_index_name_exception` naming the first rule `name` breaks.
pub fn validate(name: &str) -> Result<(), IndexError> {
    let why = if name.contains(INVALID_CHARS) {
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
        return Ok(());
    };
    Err(IndexError::invalid_new_name(name, &why))
}

#[cfg(test)]
mod tests;
