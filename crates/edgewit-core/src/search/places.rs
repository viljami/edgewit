//! Words at places of a `text` field, any of several at each: one word that has synonyms (Lucene's `SynonymQuery`), or a
//! phrase of such places (`MultiPhraseQuery`), whose last one may hold starts of words (OpenSearch's
//! `MultiPhrasePrefixQuery`). See ADR 0147.

use std::collections::BTreeSet;

use tantivy::{Term, query::EmptyQuery};

use super::{
    bm25::{Clause, TextQuery},
    compile::{
        Compiled, Context,
        access::{check_phrase, no_positions},
    },
    text::{doc_freq, stats_of, text_term},
};
use crate::{error::IndexError, fields, mapping::FieldType, stop::Pace};

/// The words that one place may hold.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Place {
    pub words: Vec<String>,
    /// In the text of the query.
    pub position: u32,
}

/// Documents with one of the words of each place, side by side.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    pub field: String,
    pub places: Vec<Place>,
    /// How far, in moves, the words may be from their places.
    pub slop: u32,
    /// How many words the starts at the last place may stand for, when that is what it holds.
    pub max_expansions: Option<usize>,
    pub boost: f32,
}

/// `query` on this shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that has no positions, or is not indexed.
pub fn compile(ctx: &Context<'_>, query: &Places) -> Result<Compiled, IndexError> {
    let path = query.field.as_str();
    match fields::lookup(ctx.mappings, path) {
        None | Some(FieldType::Object(_)) => return Ok(Box::new(EmptyQuery)),
        Some(FieldType::Text(_)) => check_phrase(ctx, path, query.places.len())?,
        Some(_) => return Err(no_positions(ctx, path)),
    }
    let mut places = query.places.clone();
    let first = places.first().map_or(0, |place| place.position);
    for place in &mut places {
        place.position -= first;
    }
    if let (Some(max), Some(last)) = (query.max_expansions, places.last_mut()) {
        last.words = expand(ctx, path, &last.words, max);
    }
    if places.is_empty() || places.iter().any(|place| place.words.is_empty()) {
        return Ok(Box::new(EmptyQuery));
    }
    let stats = stats_of(ctx, path);
    let clause = |places: &[Place]| -> Clause {
        let mut found = Clause {
            boost: query.boost,
            slop: query.slop,
            ..Clause::default()
        };
        for (at, place) in places.iter().enumerate() {
            let mut terms = place.words.iter().map(|word| text_term(ctx, path, word));
            found
                .terms
                .extend(terms.next().map(|term| (term, place.position)));
            found.others.extend(terms.map(|term| (at, term)));
        }
        found
    };
    let clauses = match (places.as_slice(), query.max_expansions) {
        // Words of one place, not of a phrase: the score of each counts.
        ([place], Some(_)) => {
            let words = place.words.iter().map(|word| {
                let mut one = clause(&[Place {
                    words: vec![word.clone()],
                    position: 0,
                }]);
                one.doc_freqs = one
                    .terms
                    .iter()
                    .map(|(term, _)| doc_freq(ctx, term))
                    .collect();
                one.idf = stats.phrase_idf(&one.doc_freqs);
                one
            });
            words.collect()
        }
        ([place], None) => {
            // Lucene keeps the words in the order of their bytes, and weighs them as the most frequent one.
            let mut words = place.words.clone();
            words.sort_unstable();
            let mut one = clause(&[Place { words, position: 0 }]);
            let words = place.words.iter();
            let most = words
                .map(|word| doc_freq(ctx, &text_term(ctx, path, word)))
                .max()
                .unwrap_or(0);
            one.doc_freqs = vec![most];
            one.idf = stats.idf(most);
            vec![one]
        }
        (places, _) => {
            let mut phrase = clause(places);
            let words = places.iter().flat_map(|place| &place.words);
            phrase.doc_freqs = words
                .map(|word| doc_freq(ctx, &text_term(ctx, path, word)))
                .collect();
            if !phrase.others.is_empty() {
                phrase.doc_freqs.retain(|doc_freq| *doc_freq > 0);
            }
            phrase.idf = stats.phrase_idf(&phrase.doc_freqs);
            vec![phrase]
        }
    };
    let found = TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses,
        minimum: 1,
        stats,
    };
    Ok(super::text::scored(ctx, found, query.boost))
}

/// The indexed words of `path` that start with one of `starts`, those of the first one first and in the order of the
/// index, `max` of them at most. As in OpenSearch, one of the next start's may be over that.
pub(super) fn expand(ctx: &Context<'_>, path: &str, starts: &[String], max: usize) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for start in starts {
        for word in starting_with(ctx, path, start, max) {
            // One start may be that of another.
            if !found.contains(&word) {
                found.push(word);
            }
            if found.len() >= max {
                break;
            }
        }
        if found.len() > max {
            break;
        }
    }
    found
}

/// The indexed words of `path` that start with `start`, in order, `max` of them at most.
fn starting_with(ctx: &Context<'_>, path: &str, start: &str, max: usize) -> Vec<String> {
    let mut base = Term::from_field_json_path(ctx.schema.text, path, true);
    base.append_type_and_str("");
    let word_at = base.serialized_value_bytes().len();
    let mut wanted = base.serialized_value_bytes().to_vec();
    wanted.extend_from_slice(start.as_bytes());
    let mut found = BTreeSet::new();
    let mut pace = Pace::default();
    for reader in ctx.searcher.segment_readers() {
        let Ok(index) = reader.inverted_index(ctx.schema.text) else {
            continue;
        };
        let Ok(mut stream) = index.terms().range().ge(&wanted).into_stream() else {
            continue;
        };
        while !pace.late() && stream.advance() {
            let key = stream.key();
            if !key.starts_with(&wanted) {
                break;
            }
            if let Ok(word) = std::str::from_utf8(&key[word_at..]) {
                found.insert(word.to_owned());
            }
            if found.len() >= max
                && found
                    .last()
                    .is_some_and(|last| last.as_bytes() <= &key[word_at..])
            {
                break;
            }
        }
    }
    found.into_iter().take(max).collect()
}
