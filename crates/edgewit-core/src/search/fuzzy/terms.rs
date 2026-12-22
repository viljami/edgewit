//! The terms a fuzzy query expands to, as Lucene's `FuzzyTermsEnum` and `TopTermsRewrite` find them: every term of
//! the field within the edit distance (a transposition counting as one edit when asked), sharing the query term's
//! first `prefix_length` characters, each with Lucene's boost `1 - edits / min(length)`; the best `size` by boost,
//! ties to the smaller term, in term order.

use std::collections::BTreeMap;

use crate::stop::Pace;
use tantivy::{Searcher, schema::Field};

/// One term of the expansion.
#[derive(Debug, Clone, PartialEq)]
pub struct Expanded {
    pub text: String,
    pub boost: f32,
}

/// How a term must look like the query term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub max_edits: usize,
    pub prefix_length: usize,
    pub transpositions: bool,
}

/// The terms of `field` under `base` (a JSON path and the string type) that `rule` lets match `term`, with their
/// boosts; all of them, or the best `size`, in term order.
pub fn expand(
    searcher: &Searcher,
    field: Field,
    base: &[u8],
    term: &str,
    rule: Rule,
    size: Option<usize>,
) -> tantivy::Result<Vec<Expanded>> {
    let query: Vec<char> = term.chars().collect();
    // Lucene asks for the exact term alone when no edit is allowed or the prefix is the whole term.
    let exact = rule.max_edits == 0 || rule.prefix_length >= term.encode_utf16().count();
    let prefix: String = query.iter().take(rule.prefix_length).collect();
    let mut start = base.to_vec();
    start.extend_from_slice(prefix.as_bytes());
    let mut found: BTreeMap<String, f32> = BTreeMap::new();
    let mut pace = Pace::default();
    for reader in searcher.segment_readers() {
        let index = reader.inverted_index(field)?;
        let mut stream = index.terms().range().ge(&start).into_stream()?;
        while !pace.late() && stream.advance() {
            if !stream.key().starts_with(&start) {
                break;
            }
            let Ok(text) = std::str::from_utf8(&stream.key()[base.len()..]) else {
                continue;
            };
            if found.contains_key(text) {
                continue;
            }
            let candidate: Vec<char> = text.chars().collect();
            let edits = if exact {
                (candidate == query).then_some(0)
            } else {
                edits(
                    &query[prefix.chars().count()..],
                    &candidate[prefix.chars().count()..],
                    rule,
                )
            };
            if let Some(edits) = edits {
                found.insert(text.to_owned(), boost(edits, candidate.len(), query.len()));
            }
        }
    }
    let mut terms: Vec<Expanded> = found
        .into_iter()
        .map(|(text, boost)| Expanded { text, boost })
        .collect();
    if let Some(size) = size {
        // Best boost first, then the smaller term, as Lucene's queue keeps them.
        terms.sort_by(|a, b| {
            b.boost
                .total_cmp(&a.boost)
                .then_with(|| a.text.cmp(&b.text))
        });
        terms.truncate(size);
        terms.sort_by(|a, b| a.text.cmp(&b.text));
    }
    Ok(terms)
}

/// Lucene's boost of a term `edits` away: 1 for the term itself, else `1 - edits / min(lengths)` in `f32`.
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
