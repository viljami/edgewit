//! Words at places of a `text` field, any of several at each: one word that has synonyms (Lucene's `SynonymQuery`), or a
//! phrase of such places (`MultiPhraseQuery`), whose last one may hold starts of words (OpenSearch's
//! `MultiPhrasePrefixQuery`). See ADR 0147.

use std::{collections::BTreeSet, ops::RangeInclusive};

use tantivy::{Term, query::EmptyQuery};

use super::{
    bm25::{Clause, TextQuery, spans::Placed},
    compile::{
        Compiled, Context,
        access::{check_phrase, no_positions},
    },
    pairs,
    spans::{self, Part},
    text::{held_by, stats_of, text_term},
};
use crate::{
    analysis::kept::LONGEST,
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings, typing::Typed, words::STARTS},
    similarity::Held,
    stop::Pace,
};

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
        // The start of a word that has a place before it is a phrase, whatever was there.
        Some(FieldType::Text(_)) => match query.places.last() {
            Some(last) if query.max_expansions.is_some() && last.position > 0 => {
                check_phrase(ctx, path, 2)?;
            }
            _ => check_phrase(ctx, path, query.places.len())?,
        },
        Some(_) => return Err(no_positions(ctx, path)),
    }
    if let Some(found) = by_starts(ctx, query) {
        return Ok(found);
    }
    let mut places = query.places.clone();
    let first = places.first().map_or(0, |place| place.position);
    for place in &mut places {
        place.position -= first;
    }
    if let Some((path, pairs)) = pairs::of_places(ctx.mappings, query) {
        return Ok(found(ctx, &path, &pairs, query, true));
    }
    if let (Some(max), Some(last)) = (query.max_expansions, places.last_mut()) {
        last.words = expand(ctx, path, &last.words, max);
    }
    if places.is_empty() || places.iter().any(|place| place.words.is_empty()) {
        return Ok(Box::new(EmptyQuery));
    }
    let apart = query.max_expansions.is_some();
    Ok(found(ctx, path, &places, query, apart))
}

/// Documents with one of the words of each of `places` at `path`. With `apart` those of a single place have a score each,
/// and else they are synonyms.
fn found(ctx: &Context<'_>, path: &str, places: &[Place], query: &Places, apart: bool) -> Compiled {
    let stats = stats_of(ctx, path);
    let held = |term: &Term| held_by(ctx, path, &stats.weighing, term);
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
    let clauses = match places {
        // Words of one place, not of a phrase: the score of each counts.
        [place] if apart => {
            let words = place.words.iter().map(|word| {
                let mut one = clause(&[Place {
                    words: vec![word.clone()],
                    position: 0,
                }]);
                one.held = one.terms.iter().map(|(term, _)| held(term)).collect();
                one.idf = stats.phrase_idf(&one.held);
                one
            });
            words.collect()
        }
        [place] => {
            // Lucene keeps the words in the order of their bytes, and weighs them as the most frequent one.
            let mut words = place.words.clone();
            words.sort_unstable();
            let mut one = clause(&[Place { words, position: 0 }]);
            let words = place.words.iter();
            let together = words.fold(Held::default(), |sum, word| {
                let one = held(&text_term(ctx, path, word));
                Held {
                    documents: sum.documents.max(one.documents),
                    occurrences: sum.occurrences + one.occurrences,
                }
            });
            one.held = vec![together];
            one.idf = stats.idf(together.documents);
            vec![one]
        }
        places => {
            let mut phrase = clause(places);
            let words = places.iter().flat_map(|place| &place.words);
            phrase.held = words
                .map(|word| held(&text_term(ctx, path, word)))
                .collect();
            if !phrase.others.is_empty() {
                phrase.held.retain(|term| term.documents > 0);
            }
            phrase.idf = stats.phrase_idf(&phrase.held);
            vec![phrase]
        }
    };
    let found = TextQuery {
        field: ctx.schema.text,
        path: path.to_owned(),
        clauses,
        minimum: 1,
        boost: 1.0,
        stats,
    };
    super::text::scored(ctx, found, query.boost)
}

/// The phrase `query` whose last place holds starts of words, found by the starts that its field has in the index; `None`
/// when it has none of their lengths, or the words may be apart. Words missing before the first of several count, as in
/// OpenSearch: it matches where the text has as many before it.
fn by_starts(ctx: &Context<'_>, query: &Places) -> Option<Compiled> {
    if query.max_expansions.is_none() || query.slop > 0 {
        return None;
    }
    let (path, lengths) = starts_of(ctx.mappings, &query.field)?;
    let (last, before) = query.places.split_last()?;
    let is_kept = |start: &String| {
        let length = start.encode_utf16().count();
        lengths.contains(&length)
    };
    if !last.words.iter().all(is_kept) {
        return None;
    }
    if before.is_empty() {
        return Some(found(ctx, &path, &query.places, query, false));
    }
    let any = |path: &str, place: &Place| -> Part<Placed> {
        let words = place.words.iter();
        let mut words: Vec<Part<Placed>> = words.map(|word| spans::word(ctx, path, word)).collect();
        match words.pop() {
            Some(word) if words.is_empty() => word,
            last => {
                words.extend(last);
                Part::Any(words)
            }
        }
    };
    let mut parts = Vec::new();
    let mut next = 0;
    for place in before {
        if place.position > next {
            parts.push(Part::Gap(spans::whole(place.position - next)));
        }
        parts.push(any(&query.field, place));
        next = place.position + 1;
    }
    if last.position > next {
        parts.push(Part::Gap(spans::whole(last.position - next)));
    }
    parts.push(any(&path, last));
    Some(spans::of_part(
        ctx,
        &query.field,
        Part::phrase(parts),
        query.boost,
    ))
}

/// Where the index has the starts of the words of the `text` field at `path`, and how long they are.
pub(super) fn starts_of(
    mappings: &Mappings,
    path: &str,
) -> Option<(String, RangeInclusive<usize>)> {
    if let Some(parts) = mappings.typed_parts(path) {
        return matches!(parts.on, Typed::Runs(_)).then(|| (parts.starts(), 0..=LONGEST));
    }
    let lengths = mappings.keeps_starts(path)?;
    Some((format!("{path}{STARTS}"), lengths.min..=lengths.max))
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
