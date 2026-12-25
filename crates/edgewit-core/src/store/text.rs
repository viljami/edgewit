//! How `text` values are indexed (ADR 0011): Edgewit's analyzers run before tantivy, and each path's tokens go into
//! the `_text` JSON field with their positions, through a tokenizer that only reads them back. Each path's length
//! in tokens goes into the `_norms` JSON field's fast column, for BM25 as Lucene computes it.

use std::collections::{BTreeMap, BTreeSet};

use tantivy::{
    Index,
    schema::OwnedValue,
    tokenizer::{Token, TokenStream, Tokenizer, TokenizerManager},
};

use objects::InObjects;

use crate::{analysis::Analyzer, fields::Indexed, geo::shape::pieces::Indexable};

/// The JSON field of analyzed `text` tokens.
pub const TEXT: &str = "_text";
/// The JSON field of `text` lengths, in tokens.
pub const NORMS: &str = "_norms";
/// Ends the name in [`NORMS`] of how many tokens of a path share the position of the one before.
pub const SHARED: char = '\u{1E}';
/// End the names in [`NORMS`] of the west, east, south and north of a path's shapes, whose pieces are under the path itself.
pub const SIDES: [&str; 4] = ["\u{1E}w", "\u{1E}e", "\u{1E}s", "\u{1E}n"];
/// End the names in [`NORMS`] of two numbers for each `nested` object with a path's texts (ADR 0274): how many positions
/// its texts take after those of the object before, and their length.
pub const OBJECTS: [&str; 2] = ["\u{1E}p", "\u{1E}l"];
/// The tokenizer of [`TEXT`].
pub const TOKENIZER: &str = "edgewit_positioned";

/// Separates tokens in the encoded text.
const TOKEN_SEP: char = '\u{1F}';
/// Separates a token's position from its text.
const POSITION_SEP: char = '\u{1E}';

/// Separates how often a token counts from its position, when that is more than once.
const TIMES_SEP: char = '*';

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

/// The `_text` and `_norms` values for the text values and shapes in `values`, or `None` when there are none.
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
    let mut in_objects = objects::of(values);
    for (path, (analyzer, values)) in by_path {
        let mut objects = in_objects.remove(path);
        let (encoded, length, shared) = encode(&values, analyzer, objects.as_mut());
        for (name, numbers) in OBJECTS
            .iter()
            .zip(objects.and_then(InObjects::told).into_iter().flatten())
        {
            norms.push((format!("{path}{name}"), numbers));
        }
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
    shapes(values, &mut norms);
    if norms.is_empty() {
        return None;
    }
    Some((OwnedValue::Object(texts), OwnedValue::Object(norms)))
}

/// Adds the shapes in `values` to `norms`.
fn shapes(values: &[(String, Indexed)], norms: &mut Vec<(String, OwnedValue)>) {
    let mut by_path: BTreeMap<&str, Vec<&Indexable>> = BTreeMap::new();
    for (path, value) in values {
        if let Indexed::Shape(shape) = value {
            by_path.entry(path).or_default().push(shape);
        }
    }
    for (path, shapes) in by_path {
        let codes = shapes
            .iter()
            .map(|shape| OwnedValue::Str(shape.code.clone()));
        norms.push((path.to_owned(), OwnedValue::Array(codes.collect())));
        for (index, side) in SIDES.iter().enumerate() {
            let steps = shapes
                .iter()
                .map(|shape| OwnedValue::I64(shape.bounds[index].into()));
            norms.push((format!("{path}{side}"), OwnedValue::Array(steps.collect())));
        }
    }
}

/// One path's values as positioned tokens, and its length: how many positions have tokens, and how many tokens share the
/// position of the one before. Lucene leaves these out of the length of a document, but not of the average one.
/// `objects` learn where theirs are.
fn encode(
    values: &[&str],
    analyzer: &Analyzer,
    mut objects: Option<&mut InObjects>,
) -> (String, u32, u32) {
    let mut encoded = String::new();
    let (mut length, mut shared) = (0_u32, 0_u32);
    let mut last = None;
    let mut seen = BTreeSet::new();
    if analyzer.keeps_once() {
        // A word is kept for the first of the objects that have it.
        if let Some(objects) = &mut objects {
            objects.give_up();
        }
    }
    analyzer.each_of_values(values, |value, token| {
        if analyzer.keeps_once() && !seen.insert(token.text.clone()) {
            return;
        }
        if !encoded.is_empty() {
            encoded.push(TOKEN_SEP);
        }
        encoded.push_str(&token.position.to_string());
        let mut times = 1;
        if token.frequency > 1 && !analyzer.keeps_once() {
            times = token.frequency;
            encoded.push(TIMES_SEP);
            encoded.push_str(&times.to_string());
        }
        encoded.push(POSITION_SEP);
        encoded.extend(
            token
                .text
                .chars()
                .filter(|&c| c != TOKEN_SEP && c != POSITION_SEP),
        );
        // The length of a text whose words are kept once is how many it has, wherever they are.
        let mut counted = times;
        if last == Some(token.position) && !analyzer.keeps_once() {
            shared += 1;
            counted -= 1;
        }
        length += counted;
        if let Some(objects) = &mut objects {
            objects.add(value, token.position, counted);
        }
        last = Some(token.position);
    });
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
            again: 0,
        }
    }
}

struct PositionedStream<'a> {
    parts: std::str::Split<'a, char>,
    token: Token,
    /// How often `token` still counts.
    again: u32,
}

impl TokenStream for PositionedStream<'_> {
    fn advance(&mut self) -> bool {
        if let Some(left) = self.again.checked_sub(1) {
            self.again = left;
            return true;
        }
        for part in self.parts.by_ref() {
            let Some((position, text)) = part.split_once(POSITION_SEP) else {
                continue;
            };
            let (position, times) = position.split_once(TIMES_SEP).unwrap_or((position, "1"));
            let (Ok(position), Ok(times)) = (position.parse(), times.parse::<u32>()) else {
                continue;
            };
            self.again = times.saturating_sub(1);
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

mod objects;

#[cfg(test)]
mod tests;
