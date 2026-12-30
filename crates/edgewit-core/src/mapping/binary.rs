//! The `binary` field type (ADR 0195): Base64 text that a document keeps and nothing searches.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/binary/>
//!
//! It is checked and indexed only with `store` or `doc_values`, which are off unless the mapping says otherwise. That is
//! kept as the `index` and `doc_values` that other fields have, so that whoever asks for those needs to know no more.

use base64::{
    Engine, alphabet,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig, general_purpose},
};
use serde_json::{Map, Value};

use super::options::{self, Options};
use crate::error::IndexError;

/// As Jackson reads it: padded, whatever the bits are that the last letter has too many of.
const READER: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::RequireCanonical)
        .with_decode_allow_trailing_bits(true),
);

/// Reads `param` into `options`; `false` for a parameter the type does not have.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    match param {
        "store" | "doc_values" => options::leaf_param(options, path, param, value),
        // It has none, whatever this says.
        "index" => Ok(value.is_boolean()),
        _ => Ok(false),
    }
}

/// Turns off what the mapping of the field at `path` does not ask for; whether it asks for anything.
pub(super) fn settle(options: &mut Options, path: &str) -> bool {
    let given = options.entry(path.to_owned()).or_default();
    let stored = given.remove("store").unwrap_or(Value::Bool(false));
    given.insert("index".to_owned(), stored);
    given.entry("doc_values").or_insert(Value::Bool(false));
    shown(given).next().is_some()
}

/// The parameters as `GET` shows them.
pub(super) fn shown(given: &Map<String, Value>) -> impl Iterator<Item = (String, Value)> {
    [("index", "store"), ("doc_values", "doc_values")]
        .into_iter()
        .filter(|(kept, _)| given.get(*kept) == Some(&Value::Bool(true)))
        .map(|(_, name)| (name.to_owned(), Value::Bool(true)))
}

/// The bytes that `text` stands for; `None` when it is not Base64. Like OpenSearch, it takes padded texts one after the
/// other, and spaces between groups of four letters.
#[must_use]
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let mut rest = text.as_bytes();
    let mut out = Vec::with_capacity(rest.len() / 4 * 3);
    loop {
        rest = rest.trim_ascii_start();
        if rest.is_empty() {
            return Some(out);
        }
        let (group, after) = rest.split_at_checked(4)?;
        READER.decode_vec(group, &mut out).ok()?;
        rest = after;
    }
}

/// `bytes` as OpenSearch shows doc values.
#[must_use]
pub fn encode(bytes: &[u8]) -> String {
    general_purpose::STANDARD_NO_PAD.encode(bytes)
}

/// The bytes that [`encode`] wrote.
#[must_use]
pub fn of_values(text: &str) -> Option<Vec<u8>> {
    general_purpose::STANDARD_NO_PAD.decode(text).ok()
}

#[cfg(test)]
mod tests;
