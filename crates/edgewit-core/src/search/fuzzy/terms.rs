//! The terms a fuzzy query expands to, as Lucene's `FuzzyTermsEnum` and `TopTermsRewrite` find them: every term of
//! the field within the edit distance (a transposition counting as one edit when asked), sharing the query term's
//! first `prefix_length` characters, each with Lucene's boost `1 - edits / min(length)`; the best `size` by boost,
//! ties to the smaller term, in term order.

use std::collections::BTreeMap;

use tantivy::{Searcher, Term, query::FuzzyTermQuery, schema::Field};

use super::automaton::After;
use crate::stop::Pace;

/// One term of the expansion.
#[derive(Debug, Clone, PartialEq)]
pub struct Expanded {
    pub text: String,
    pub boost: f32,
}

impl Expanded {
    /// What the term's score is multiplied by: its boost, but never less than 0.
    #[must_use]
    pub fn weight(&self) -> f32 {
        self.boost.max(0.0)
    }
}

/// How a term must look like the query term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub max_edits: usize,
    pub prefix_length: usize,
    pub transpositions: bool,
}

/// The longest word an automaton is built for, in characters: its memory grows with the word. The terms that share a longer
/// word's prefix are all read.
const LONGEST: usize = 64;

/// The terms of `field` under `base` (a JSON path and the string type) that `rule` lets match `term`, with their
/// boosts; all of them, or the best `size`, in term order.
///
/// # Errors
///
/// Any tantivy failure.
pub fn expand(
    searcher: &Searcher,
    field: Field,
    base: &[u8],
    term: &str,
    rule: Rule,
    size: Option<usize>,
) -> tantivy::Result<Vec<Expanded>> {
    let query: Vec<char> = term.chars().collect();
    let (prefix, rest) = query.split_at(rule.prefix_length.min(query.len()));
    let mut start = base.to_vec();
    start.extend(prefix.iter().collect::<String>().bytes());
    let near = FuzzyTermQuery::new(
        Term::from_field_text(field, &rest.iter().collect::<String>()),
        u8::try_from(rule.max_edits).unwrap_or(u8::MAX),
        rule.transpositions,
    );
    let mut found: BTreeMap<String, f32> = BTreeMap::new();
    let mut pace = Pace::default();
    for reader in searcher.segment_readers() {
        let index = reader.inverted_index(field)?;
        let near = After {
            start: start.clone(),
            word: (rest.len() <= LONGEST)
                .then(|| near.automaton())
                .transpose()?,
        };
        let mut stream = index.terms().search(near).into_stream()?;
        while !pace.late() && stream.advance() {
            let Ok(text) = std::str::from_utf8(&stream.key()[base.len()..]) else {
                continue;
            };
            if found.contains_key(text) {
                continue;
            }
            let candidate: Vec<char> = text.chars().collect();
            if let Some(edits) = edits(rest, &candidate[prefix.len()..], rule)
                // Lucene finds nothing near an empty text.
                && (edits == 0 || !query.is_empty())
            {
                found.insert(text.to_owned(), boost(edits, candidate.len(), query.len()));
            }
            // Holds no more than twice what it keeps, however many terms are near.
            if let Some(size) = size
                && found.len() > size.saturating_mul(2)
            {
                found = best(found, size);
            }
        }
    }
    if let Some(size) = size {
        found = best(found, size);
    }
    Ok(found
        .into_iter()
        .map(|(text, boost)| Expanded { text, boost })
        .collect())
}

/// The `size` terms with the best boost, then the smaller ones, as Lucene's queue keeps them.
fn best(found: BTreeMap<String, f32>, size: usize) -> BTreeMap<String, f32> {
    let mut terms: Vec<(String, f32)> = found.into_iter().collect();
    // Stable, so equal boosts stay in term order.
    terms.sort_by(|(_, a), (_, b)| b.total_cmp(a));
    terms.truncate(size);
    terms.into_iter().collect()
}

/// Lucene's boost of a term `edits` away: 1 for the term itself, else `1 - edits / min(lengths)` in `f32`.
/// Less than 0 for a term shorter than its edits, which ranks it last; a score takes that as 0.
fn boost(edits: usize, candidate: usize, query: usize) -> f32 {
    if edits == 0 {
        return 1.0;
    }
    let shortest = candidate.min(query);
    let (edits, shortest) = (
        u16::try_from(edits).unwrap_or(u16::MAX),
        u16::try_from(shortest).unwrap_or(u16::MAX),
    );
    1.0 - f32::from(edits) / f32::from(shortest)
}

/// The edit distance between `a` and `b` when it is at most `rule.max_edits`: insertions, deletions, substitutions
/// and, with `transpositions`, swaps of neighbours (Lucene's restricted Damerau-Levenshtein).
#[must_use]
pub fn edits(a: &[char], b: &[char], rule: Rule) -> Option<usize> {
    let max = rule.max_edits;
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let width = b.len() + 1;
    let mut rows = vec![vec![0_usize; width]; a.len() + 1];
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        rows[i][0] = i;
        let mut best = rows[i][0];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut cell = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + cost);
            if rule.transpositions && i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1]
            {
                cell = cell.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = cell;
            best = best.min(cell);
        }
        if best > max {
            return None;
        }
    }
    let found = rows[a.len()][b.len()];
    (found <= max).then_some(found)
}
