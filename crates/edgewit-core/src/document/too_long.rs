//! Text values whose tokens cannot be indexed.

use crate::{
    analysis::{MAX_TERM_BYTES, TooLong, budget::MAX_BYTES},
    error::IndexError,
};

/// Lucene's error for a token that is too long for its index, and Edgewit's for a text with too many of them.
pub fn error(field: &str, why: &TooLong) -> IndexError {
    let TooLong::Term(term) = why else {
        return IndexError::illegal_argument(format!(
            "the analyzer of field [{field}] makes more than {} MB of tokens from one text, which is more than Edgewit \
             can hold",
            MAX_BYTES / 1024 / 1024
        ));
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
