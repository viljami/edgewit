//! How `text` values are indexed (ADR 0011): Edgewit's analyzers run before tantivy, and each path's tokens go into
//! the `_text` JSON field with their positions, through a tokenizer that only reads them back. Each path's length
//! in tokens goes into the `_norms` JSON field's fast column, for BM25 as Lucene computes it.

use std::collections::BTreeMap;

use tantivy::{
    Index,
    schema::OwnedValue,
    tokenizer::{Token, TokenStream, Tokenizer, TokenizerManager},
};

use crate::fields::Indexed;

/// The JSON field of analyzed `text` tokens.
pub const TEXT: &str = "_text";
/// The JSON field of `text` lengths, in tokens.
pub const NORMS: &str = "_norms";
/// The tokenizer of [`TEXT`].
pub const TOKENIZER: &str = "edgewit_positioned";

/// Lucene's `position_increment_gap` for `text`: the positions between two values of one field.
const POSITION_GAP: u32 = 100;
/// Separates tokens in the encoded text.
const TOKEN_SEP: char = '\u{1F}';
/// Separates a token's position from its text.
const POSITION_SEP: char = '\u{1E}';

/// The tokenizers of an index with [`TOKENIZER`].
#[must_use]
pub fn tokenizers() -> TokenizerManager {
    let tokenizers = TokenizerManager::default();
    tokenizers.register(TOKENIZER, Positioned);
    tokenizers
}

/// Registers [`TOKENIZER`] on `index`; it must be there before documents are added or queried.
pub fn register(index: &Index) {
    index.tokenizers().register(TOKENIZER, Positioned);
}

/// The `_text` and `_norms` values for the text values in `values`, or `None` when there are none.
#[must_use]
pub fn json_objects(values: &[(String, Indexed)]) -> Option<(OwnedValue, OwnedValue)> {
    let mut by_path: BTreeMap<&str, Vec<(&str, crate::analysis::Analyzer)>> = BTreeMap::new();
    for (path, value) in values {
        if let Indexed::Text(text, analyzer) = value {
            by_path.entry(path).or_default().push((text, *analyzer));
        }
    }
    let mut texts = Vec::new();
    let mut norms = Vec::new();
    for (path, values) in by_path {
        let (encoded, length) = encode(&values);
        // A value with no tokens still has a length (0), so `exists` matches it, as Lucene's norms do.
        texts.push((path.to_owned(), OwnedValue::Str(encoded)));
        norms.push((path.to_owned(), OwnedValue::I64(i64::from(length))));
    }
    if texts.is_empty() {
        return None;
    }
    Some((OwnedValue::Object(texts), OwnedValue::Object(norms)))
}

/// One path's values as positioned tokens, and its length in tokens. Each value after the first starts
/// [`POSITION_GAP`] positions after the last token before it, as Lucene places them.
fn encode(values: &[(&str, crate::analysis::Analyzer)]) -> (String, u32) {
    let mut encoded = String::new();
    let mut length = 0_u32;
    // The position before the next value's first token, as Lucene's `FieldInvertState.position` (-1 at start).
    let mut before = -1_i64;
    for (index, (text, analyzer)) in values.iter().enumerate() {
        if index > 0 {
            before += i64::from(POSITION_GAP);
        }
        let mut last = before;
        for token in analyzer.analyze(text) {
            let position = before + 1 + i64::from(token.position);
            if !encoded.is_empty() {
                encoded.push(TOKEN_SEP);
            }
            encoded.push_str(&position.to_string());
            encoded.push(POSITION_SEP);
            encoded.extend(
                token
                    .text
                    .chars()
                    .filter(|&c| c != TOKEN_SEP && c != POSITION_SEP),
            );
            last = position;
            length += 1;
        }
        before = last;
    }
    (encoded, length)
}

/// Reads back tokens that [`encode`] wrote.
#[derive(Clone)]
struct Positioned;

impl Tokenizer for Positioned {
    type TokenStream<'a> = PositionedStream<'a>;

    fn token_stream<'a>(&'a mut self, text: &'a str) -> PositionedStream<'a> {
        PositionedStream {
            parts: text.split(TOKEN_SEP),
            token: Token::default(),
        }
    }
}

struct PositionedStream<'a> {
    parts: std::str::Split<'a, char>,
    token: Token,
}

impl TokenStream for PositionedStream<'_> {
    fn advance(&mut self) -> bool {
        for part in self.parts.by_ref() {
            let Some((position, text)) = part.split_once(POSITION_SEP) else {
                continue;
            };
            let Ok(position) = position.parse() else {
                continue;
            };
            self.token.position = position;
            self.token.position_length = 1;
            self.token.text.clear();
            self.token.text.push_str(text);
            return true;
        }
        false
    }

    fn token(&self) -> &Token {
        &self.token
    }

    fn token_mut(&mut self) -> &mut Token {
        &mut self.token
    }
}

#[cfg(test)]
mod tests;
