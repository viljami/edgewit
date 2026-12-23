//! How `text` values are indexed (ADR 0011): Edgewit's analyzers run before tantivy, and each path's tokens go into
//! the `_text` JSON field with their positions, through a tokenizer that only reads them back. Each path's length
//! in tokens goes into the `_norms` JSON field's fast column, for BM25 as Lucene computes it.

use std::collections::BTreeMap;

use tantivy::{
    Index,
    schema::OwnedValue,
    tokenizer::{Token, TokenStream, Tokenizer, TokenizerManager},
};

use crate::{analysis::Analyzer, fields::Indexed};

/// The JSON field of analyzed `text` tokens.
pub const TEXT: &str = "_text";
/// The JSON field of `text` lengths, in tokens.
pub const NORMS: &str = "_norms";
/// Ends the name in [`NORMS`] of how many tokens of a path share the position of the one before.
pub const SHARED: char = '\u{1E}';
/// The tokenizer of [`TEXT`].
pub const TOKENIZER: &str = "edgewit_positioned";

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
    // The values of a path are of one field, so they have one analyzer.
    let mut by_path: BTreeMap<&str, (&Analyzer, Vec<&str>)> = BTreeMap::new();
    for (path, value) in values {
        if let Indexed::Text(text, analyzer) = value {
            let (_, values) = by_path.entry(path).or_insert((analyzer, Vec::new()));
            values.push(text);
        }
    }
    let mut texts = Vec::new();
    let mut norms = Vec::new();
    for (path, (analyzer, values)) in by_path {
        let (encoded, length, shared) = encode(&values, analyzer);
        // A value with no tokens still has a length (0), so `exists` matches it, as Lucene's norms do.
        texts.push((path.to_owned(), OwnedValue::Str(encoded)));
        norms.push((path.to_owned(), OwnedValue::I64(i64::from(length))));
        if shared > 0 {
            norms.push((
                format!("{path}{SHARED}"),
                OwnedValue::I64(i64::from(shared)),
            ));
        }
    }
    if texts.is_empty() {
        return None;
    }
    Some((OwnedValue::Object(texts), OwnedValue::Object(norms)))
}

/// One path's values as positioned tokens, and its length: how many positions have tokens, and how many tokens share the
/// position of the one before. Lucene leaves these out of the length of a document, but not of the average one.
fn encode(values: &[&str], analyzer: &Analyzer) -> (String, u32, u32) {
    let mut encoded = String::new();
    let (mut length, mut shared) = (0_u32, 0_u32);
    let mut last = None;
    for token in analyzer.analyze_values(values).into_iter().flatten() {
        if !encoded.is_empty() {
            encoded.push(TOKEN_SEP);
        }
        encoded.push_str(&token.position.to_string());
        encoded.push(POSITION_SEP);
        encoded.extend(
            token
                .text
                .chars()
                .filter(|&c| c != TOKEN_SEP && c != POSITION_SEP),
        );
        if last == Some(token.position) {
            shared += 1;
        } else {
            length += 1;
        }
        last = Some(token.position);
    }
    (encoded, length, shared)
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
