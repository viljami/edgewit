//! Text values whose tokens cannot be indexed.

use crate::{
    analysis::{MAX_TERM_BYTES, TooLong, budget::MAX_BYTES, kept::Kept},
    error::IndexError,
    mapping::{Mappings, TextField, words::PAIRS},
};

/// Refuses `value` for the `text` field `field` at `path` when a token of it, or two next to each other in a field with
/// `index_phrases`, is too long for the index.
///
/// # Errors
///
/// Those of [`error`].
pub fn check(
    mappings: &Mappings,
    path: &str,
    field: &TextField,
    value: &str,
) -> Result<(), IndexError> {
    if !mappings.is_indexed(path) {
        return Ok(());
    }
    let analyzer = field.index_analyzer();
    if let Some(why) = analyzer.too_long(value) {
        return Err(error(path, &why));
    }
    if mappings.keeps_pairs(path)
        && let Some(why) = analyzer.keeping(Kept::Pairs, false).too_long(value)
    {
        return Err(error(&format!("{path}{PAIRS}"), &why));
    }
    Ok(())
}

/// Refuses `value` for the `keyword` or `wildcard` field at `path` when Lucene could not index it, or keep it in a column.
///
/// # Errors
///
/// Lucene's `illegal_argument_exception`.
pub fn check_keyword(mappings: &Mappings, path: &str, value: &str) -> Result<(), IndexError> {
    // No normalizer makes a text more than four times as long.
    if value.len() <= MAX_TERM_BYTES / 4 || mappings.ignores(path, value) {
        return Ok(());
    }
    let term = mappings.normalize(path, value.to_owned());
    if term.len() <= MAX_TERM_BYTES {
        return Ok(());
    }
    if mappings.is_indexed(path) && !mappings.is_wildcard(path) {
        return Err(error(path, &TooLong::Term(term)));
    }
    if mappings.has_doc_values(path) {
        return Err(IndexError::illegal_argument(format!(
            "DocValuesField \"{path}\" is too large, must be <= {MAX_TERM_BYTES}"
        )));
    }
    Ok(())
}

/// Lucene's error for a token that is too long for its index, and Edgewit's for a text with too many of them.
pub fn error(field: &str, why: &TooLong) -> IndexError {
    let term = match why {
        TooLong::Term(term) => term,
        TooLong::Refused(why) => return why.as_ref().clone(),
        TooLong::Tokens => {
            return IndexError::illegal_argument(format!(
                "the analyzer of field [{field}] makes more than {} MB of tokens from one text, which is more than \
                 Edgewit can hold",
                MAX_BYTES / 1024 / 1024
            ));
        }
    };
    let start: Vec<String> = term
        .bytes()
        .take(30)
        .map(|byte| byte.cast_signed().to_string())
        .collect();
    IndexError::illegal_argument(format!(
        "Document contains at least one immense term in field=\"{field}\" (whose UTF8 encoding is longer than the max \
         length {MAX_TERM_BYTES}), all of which were skipped.  Please correct the analyzer to not produce such terms.  \
         The prefix of the first immense term is: '[{}]...', original message: bytes can be at most {MAX_TERM_BYTES} in \
         length; got {}",
        start.join(", "),
        term.len()
    ))
}

#[cfg(test)]
mod tests;
