//! `significant_text`: as `significant_terms`, for the words of a `text` field. No column has these, so a shard reads
//! the text of each document of the bucket from its `_source` and splits it into words again.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/significant-text/>

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Arc,
};

use serde_json::Value;
use tantivy::{
    DocAddress, DocId, DocSet, TERMINATED, Term, query::Weight, schema::IndexRecordOption,
};

use super::Found;
use crate::{
    aggs::{
        objects::Source,
        plan::Plan,
        reader::Reader,
        request::{Agg, AggKind},
        state::Bucket,
        values::{Key, Typed},
    },
    analysis::{Analyzer, Token},
    breaker,
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
    murmur::murmur3,
    search::{compile::Context, text as words},
};

pub(in crate::aggs) const NAME: &str = "significant_text";

/// How many words in a row, seen before in other documents or earlier in the same one, are a copy.
const COPIED: usize = 6;

/// Where the words come from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Texts {
    /// `source_fields`, if not the field itself.
    pub(super) fields: Option<Vec<String>>,
    /// `filter_duplicate_text`.
    pub(super) drops_copies: bool,
}

/// How `agg` reads the field at `path`, and what splits its text into words; nothing for another aggregation.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a field whose values are not split into words and for one that is not
/// indexed.
pub fn plan(
    agg: &Agg,
    mappings: &Mappings,
    path: &str,
) -> Result<Option<(Typed, Option<Analyzer>)>, IndexError> {
    if !is_text(agg) {
        return Ok(None);
    }
    if let Some(taken) = &agg.source.derived {
        return Err(no_analyzer(&taken.path));
    }
    let analyzer = match fields::lookup(mappings, path) {
        _ if mappings.flat(path).is_some() => return Err(no_analyzer(path)),
        None | Some(FieldType::Object(_)) => return Ok(Some((Typed::Unmapped, None))),
        Some(FieldType::Text(field)) => field.index_analyzer(),
        Some(FieldType::Keyword) => {
            let whole = || Analyzer::named("keyword").unwrap_or_else(Analyzer::standard);
            mappings
                .normalizer(path)
                .map_or_else(whole, |normalizer| normalizer.whole().clone())
        }
        Some(_) => return Err(no_analyzer(path)),
    };
    if !mappings.is_indexed(path) {
        return Err(IndexError::illegal_argument(format!(
            "Cannot search on field [{path}] since it is not indexed."
        )));
    }
    Ok(Some((Typed::Keyword, Some(analyzer))))
}

fn no_analyzer(path: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "Field [{path}] has no analyzer, but SignificantText requires an analyzed field"
    ))
}

fn is_text(agg: &Agg) -> bool {
    matches!(&agg.kind, AggKind::Significant(asked) if asked.texts.is_some())
}

/// Whether one of `aggs`, at any depth, reads text.
#[must_use]
pub fn is_in(aggs: &[Agg]) -> bool {
    aggs.iter().any(|agg| is_text(agg) || is_in(&agg.subs))
}

/// The texts that a bucket has had so far, as what remains of each run of [`COPIED`] words.
#[derive(Debug, Clone, Default)]
pub struct Copies {
    runs: HashSet<[u8; COPIED]>,
    /// The last words of the document.
    last: Vec<u8>,
}

impl Copies {
    /// Which of `tokens`, the next text of the document, are no copy. Each word counts as one byte of its hash, as in
    /// OpenSearch.
    fn fresh<'a>(&mut self, tokens: &'a [Token]) -> impl Iterator<Item = &'a Token> {
        let ends: Vec<bool> = tokens
            .iter()
            .map(|token| {
                let [byte, ..] = murmur3(token.text.as_bytes()).0.to_le_bytes();
                if self.last.len() == COPIED {
                    self.last.remove(0);
                }
                self.last.push(byte);
                let Ok(run) = <[u8; COPIED]>::try_from(self.last.as_slice()) else {
                    return false;
                };
                let is_new = self.runs.insert(run);
                if is_new {
                    breaker::grew(2 * COPIED);
                }
                !is_new
            })
            .collect();
        let copied = move |place: usize| {
            // A run that starts in the text before marks the first words of this one, as OpenSearch's buffer does.
            let from = if place < COPIED { 0 } else { place };
            ends[from..]
                .iter()
                .take(place + COPIED - from)
                .any(|ends| *ends)
        };
        let tokens = tokens.iter().enumerate();
        tokens.filter_map(move |(place, token)| (!copied(place)).then_some(token))
    }
}

/// Adds the words of `docs` to what a shard `found`.
pub(super) fn collect(
    texts: &Texts,
    agg: &Agg,
    plan: &Plan,
    reader: &Reader,
    found: &mut Found,
    docs: &[DocId],
) {
    let (Some(source), Some(analyzer)) = (&reader.source, &plan.analyzer) else {
        return;
    };
    if reader.level.is_some() {
        // Objects have no `_source` of their own.
        return;
    }
    let own = std::slice::from_ref(&plan.path);
    let paths = texts.fields.as_deref().unwrap_or(own);
    for &doc in docs {
        let Ok(written) = source.written(DocAddress::new(reader.segment, doc)) else {
            found.is_unread = true;
            return;
        };
        let mut words = BTreeSet::new();
        found.copies.last.clear();
        for text in paths.iter().flat_map(|path| values(&written, path)) {
            let tokens = analyzer.analyze(&text);
            let mut add = |token: &Token| {
                let key = Key::Text(token.text.as_str().into());
                if plan.accept.as_ref().is_none_or(|accept| accept.takes(&key)) {
                    words.insert(key);
                }
            };
            if texts.drops_copies {
                found.copies.fresh(&tokens).for_each(&mut add);
            } else {
                tokens.iter().for_each(&mut add);
            }
        }
        for word in words {
            let bucket = found.buckets.bucket(word, || Bucket::new(&agg.subs, true));
            bucket.count += 1;
        }
    }
}

/// The values at the dotted `path` of `source`, as text. What stands above the end of the path counts, as in OpenSearch,
/// so that a field inside a `text` field has its values.
fn values(source: &Value, path: &str) -> Vec<String> {
    let mut found = Vec::new();
    let parts: Vec<&str> = path.split('.').collect();
    descend(source, &parts, &mut found);
    found
}

fn descend(value: &Value, parts: &[&str], found: &mut Vec<String>) {
    match value {
        Value::Null => {}
        Value::Array(items) => items.iter().for_each(|item| descend(item, parts, found)),
        Value::Object(object) => {
            // The shortest name that is there: `a`, or `a.b` when the document has it in one piece.
            let mut names = (1..=parts.len()).map(|end| (parts[..end].join("."), &parts[end..]));
            let inside = names.find_map(|(name, rest)| {
                let value = object.get(&name).filter(|value| !value.is_null())?;
                Some((value, rest))
            });
            if let Some((value, rest)) = inside {
                descend(value, rest, found);
            }
        }
        Value::String(text) => found.push(text.clone()),
        Value::Number(_) | Value::Bool(_) => found.push(value.to_string()),
    }
}

/// How many documents that `weight` matches, or of all, have each of the words `counts` of the field of `plan`; and how
/// many documents `weight` matches.
///
/// # Errors
///
/// Any tantivy failure.
pub(super) fn tally(
    plan: &Plan,
    ctx: &Context<'_>,
    weight: Option<&dyn Weight>,
    counts: &mut BTreeMap<Key, u64>,
) -> tantivy::Result<u64> {
    let is_text = matches!(
        fields::lookup(ctx.mappings, &plan.path),
        Some(FieldType::Text(_))
    );
    let term = |key: &Key| -> Option<Term> {
        match key {
            Key::Text(text) if is_text => Some(words::text_term(ctx, &plan.path, text)),
            _ => super::background::indexed_term(ctx, &plan.path, &plan.typed, key),
        }
    };
    let mut all = 0;
    for segment in ctx.searcher.segment_readers() {
        let mut matching = None;
        if let Some(weight) = weight {
            let mut among = vec![false; segment.max_doc() as usize];
            super::background::each(segment, Some(weight), |doc| {
                all += 1;
                among[doc as usize] = true;
            })?;
            matching = Some(among);
        } else {
            all += u64::from(segment.max_doc());
        }
        for (key, count) in &mut *counts {
            let Some(term) = term(key) else {
                continue;
            };
            let index = segment.inverted_index(term.field())?;
            let Some(among) = &matching else {
                *count += u64::from(index.doc_freq(&term)?);
                continue;
            };
            let Some(mut postings) = index.read_postings(&term, IndexRecordOption::Basic)? else {
                continue;
            };
            while postings.doc() != TERMINATED {
                *count += u64::from(among[postings.doc() as usize]);
                postings.advance();
            }
        }
    }
    Ok(all)
}

/// Gives the readers of `aggs` that read text the shard `source` that has it.
pub fn prepare(aggs: &[Agg], readers: &mut [Reader], source: &Arc<Source>) {
    for (agg, reader) in aggs.iter().zip(readers) {
        if is_text(agg) {
            reader.source.get_or_insert_with(|| Arc::clone(source));
        }
        prepare(&agg.subs, &mut reader.subs, source);
    }
}

#[cfg(test)]
mod tests;
