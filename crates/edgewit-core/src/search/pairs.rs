//! Exact phrases in a field with `index_phrases` (ADR 0209): pairs of neighbouring words, each one term in the index.

use super::places::{Place, Places};
use crate::{
    analysis::{Token, kept},
    mapping::{Mappings, words::PAIRS},
};

/// The pairs that stand for the phrase `words` of a text that ends at `end`, its words at most `slop` moves apart, and the
/// path they are indexed under; `None` when the field has none, or a word is missing before one.
#[must_use]
pub fn of_words(
    mappings: &Mappings,
    (field, slop): (&str, u32),
    words: &[Token],
    end: u32,
) -> Option<(String, Vec<Token>)> {
    let positions = words.iter().map(|word| word.position);
    is_read(mappings, field, slop, positions)
        .then(|| (format!("{field}{PAIRS}"), kept::pairs(words, end)))
}

/// As [`of_words`], for a phrase that may have several words at a place.
#[must_use]
pub fn of_places(mappings: &Mappings, query: &Places) -> Option<(String, Vec<Place>)> {
    let positions = query.places.iter().map(|place| place.position);
    if query.max_expansions.is_some() || !is_read(mappings, &query.field, query.slop, positions) {
        return None;
    }
    let pairs = query.places.windows(2).map(|pair| {
        let words = pair[0].words.iter().flat_map(|first| {
            let second = pair[1].words.iter();
            second.map(move |second| format!("{first} {second}"))
        });
        Place {
            words: words.collect(),
            position: pair[0].position,
        }
    });
    Some((format!("{}{PAIRS}", query.field), pairs.collect()))
}

/// Whether OpenSearch reads the pairs for words at `positions`: two at least, each right after the one before.
fn is_read(
    mappings: &Mappings,
    field: &str,
    slop: u32,
    positions: impl ExactSizeIterator<Item = u32>,
) -> bool {
    slop == 0
        && positions.len() > 1
        && mappings.keeps_pairs(field)
        && (0..).zip(positions).all(|(at, position)| at == position)
}

#[cfg(test)]
mod tests;
