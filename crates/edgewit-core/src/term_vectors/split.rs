//! The words of the values of a field, with their places.

use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value};

use super::Kept;
use crate::{
    analysis::{Analyzer, Token, normalizer::Normalizer},
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings},
};

/// Where a word stands: Java counts the offsets in UTF-16, over all values of the field with one between two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub position: u32,
    pub start: usize,
    pub end: usize,
    /// How often the index counts the word here.
    pub times: u32,
    pub payload: Option<Box<[u8]>>,
}

/// How often a word with these `places` counts.
pub fn times(places: &[Place]) -> u64 {
    places.iter().map(|place| u64::from(place.times)).sum()
}

impl Place {
    pub(super) fn shown(&self, kept: Kept) -> Value {
        let mut shown = Map::new();
        if kept.positions {
            shown.insert("position".to_owned(), self.position.into());
        }
        if kept.offsets {
            shown.insert("start_offset".to_owned(), self.start.into());
            shown.insert("end_offset".to_owned(), self.end.into());
        }
        let payload = self.payload.as_ref().filter(|payload| !payload.is_empty());
        if let Some(payload) = payload.filter(|_| kept.payloads) {
            shown.insert("payload".to_owned(), STANDARD.encode(payload).into());
        }
        Value::Object(shown)
    }
}

/// How a value is split into words.
pub enum Split<'a> {
    Analyzed(Analyzer),
    /// The whole value is one word.
    Whole(Option<&'a Normalizer>),
}

impl<'a> Split<'a> {
    /// How the field at `path` splits its values, or the analyzer `named` in its place. As in OpenSearch, the default
    /// analyzer stands in for one that the index lacks.
    pub fn of(mappings: &'a Mappings, path: &str, named: Option<&String>) -> Self {
        if let Some(name) = named {
            let analyzers = &mappings.analyzers;
            let analyzer = analyzers.analyzer(name);
            return Self::Analyzed(analyzer.unwrap_or_else(|| analyzers.default_analyzer()));
        }
        match fields::lookup_in(&mappings.properties, path) {
            Some(FieldType::Text(text)) => Self::Analyzed(text.index_analyzer()),
            _ => Self::Whole(mappings.normalizer(path)),
        }
    }

    /// Whether the words of `values` can be read.
    ///
    /// # Errors
    ///
    /// OpenSearch's plain `exception` for a text that a filter refuses, with the reason as its cause.
    pub fn check(&self, values: &[String]) -> Result<(), IndexError> {
        let Self::Analyzed(analyzer) = self else {
            return Ok(());
        };
        let checked = values.iter().try_for_each(|value| analyzer.check(value));
        checked.map_err(|why| {
            let failed = "failed to execute term vector request";
            IndexError::of(ErrorKind::Exception, failed).with_caused_by(why)
        })
    }

    /// The words of `values`, each with its places in an index.
    pub fn words(&self, values: &[String]) -> BTreeMap<String, Vec<Place>> {
        self.placed(values, false)
    }

    /// [`Self::words`] with the places that Lucene's `MemoryIndex` gives them, in which OpenSearch splits a field again:
    /// the first value with a word starts at 0, and the next follows the last word, whatever a filter took out behind it.
    pub fn words_again(&self, values: &[String]) -> BTreeMap<String, Vec<Place>> {
        self.placed(values, true)
    }

    fn placed(&self, values: &[String], again: bool) -> BTreeMap<String, Vec<Place>> {
        let mut words: BTreeMap<String, Vec<Place>> = BTreeMap::new();
        let mut before = 0;
        let mut add = |word: Token, position: u32, [start, end]: [usize; 2]| {
            // OpenSearch counts each word of a field that it splits again once.
            let times = if again { 1 } else { word.frequency };
            words.entry(word.text).or_default().push(Place {
                position,
                start,
                end,
                times,
                payload: word.payload,
            });
        };
        match self {
            Self::Analyzed(analyzer) if again => {
                let gap = analyzer.gap().unsigned_abs();
                let mut next = None;
                for value in values {
                    let units = Units::of(value);
                    let base = next.unwrap_or(0);
                    for token in analyzer.analyze(value) {
                        let position = u32::saturating_add(base, token.position);
                        let offsets = [token.start, token.end].map(|at| before + units.at(at));
                        add(token, position, offsets);
                        next = Some(position.saturating_add(gap).saturating_add(1));
                    }
                    if next.is_some() {
                        before += units.at(value.len()) + 1;
                    }
                }
            }
            Self::Analyzed(analyzer) => {
                for (value, tokens) in values.iter().zip(analyzer.analyze_values(values)) {
                    let units = Units::of(value);
                    for token in tokens {
                        let offsets = [token.start, token.end].map(|at| before + units.at(at));
                        let position = token.position;
                        add(token, position, offsets);
                    }
                    before += units.at(value.len()) + 1;
                }
            }
            Self::Whole(normalizer) => {
                for (value, position) in values.iter().zip(0..) {
                    let word = normalizer.map_or_else(|| value.clone(), |it| it.normalize(value));
                    let end = before + Units::of(value).at(value.len());
                    let word = Token {
                        text: word,
                        ..Token::default()
                    };
                    add(word, position, [before, end]);
                    before = end + 1;
                }
            }
        }
        words
    }
}

/// How many UTF-16 units stand before each byte of a text.
enum Units {
    /// One for each byte.
    Ascii,
    Counted(Vec<usize>),
}

impl Units {
    fn of(text: &str) -> Self {
        if text.is_ascii() {
            return Self::Ascii;
        }
        let mut counted = vec![0; text.len() + 1];
        let mut units = 0;
        for (at, c) in text.char_indices() {
            counted[at..at + c.len_utf8()].fill(units);
            units += c.len_utf16();
        }
        counted[text.len()] = units;
        Self::Counted(counted)
    }

    fn at(&self, byte: usize) -> usize {
        match self {
            Self::Ascii => byte,
            Self::Counted(counted) => counted.get(byte).copied().unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests;
