//! `significant_terms`: the values that documents of a bucket have more often than those of the whole index, or than
//! those that `background_filter` finds. A shard counts the values of the bucket as `terms` does, looks up how many
//! documents of the background have each ([`background`]), and sends on the ones with the best scores ([`heuristic`]).
//! [`text`] does the same for the words of a text.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/significant-terms/>

use std::collections::BTreeMap;

use serde_json::Value;
use tantivy::DocId;

use super::{
    block,
    body::{self, flag, mistyped, refused},
    grid::whole,
    include::{self, IncludeExclude},
    keyed::Keyed,
    plan::Plan,
    reader::Reader,
    request::{Agg, AggKind},
    state::Bucket,
    values::Key,
};
use crate::{
    breaker,
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind},
    search::query::{self, Query},
    settings::Limits,
};
use heuristic::Heuristic;
use text::{Copies, Texts};

pub(super) const NAME: &str = "significant_terms";

#[derive(Debug, Clone, PartialEq)]
pub struct Significant {
    pub size: usize,
    /// The most values a shard sends on.
    shard_size: Option<usize>,
    /// The least documents of a bucket that is shown, and of one that a shard sends on.
    pub min_doc_count: u64,
    shard_min_doc_count: u64,
    pub heuristic: Heuristic,
    /// `background_filter`.
    background: Option<Query>,
    pub picks: Option<IncludeExclude>,
    hint: Option<String>,
    /// For a `significant_text`, where the words come from.
    pub texts: Option<Texts>,
}

impl Significant {
    /// The name of the type.
    #[must_use]
    pub fn name(&self) -> &'static str {
        if self.texts.is_some() {
            text::NAME
        } else {
            NAME
        }
    }

    /// As many as OpenSearch takes from a shard to be about right in the end.
    fn shard_size(&self) -> usize {
        self.shard_size
            .unwrap_or_else(|| 2 * (self.size.saturating_mul(3) / 2).saturating_add(10))
    }

    /// Refuses what OpenSearch refuses once it has the index.
    ///
    /// # Errors
    ///
    /// Its `illegal_argument_exception`.
    pub fn check(&self, limits: &Limits) -> Result<(), IndexError> {
        super::terms::check_hint(self.hint.as_deref())?;
        self.picks
            .as_ref()
            .map_or(Ok(()), |picks| picks.check_length(limits))
    }
}

/// Whether `name` is a type that [`parse`] reads.
pub(super) fn is(name: &str) -> bool {
    matches!(name, NAME | text::NAME)
}

/// The parameters in `fields` of the aggregation of type `name` that is `called` so.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid one.
pub(super) fn parse(name: &str, called: &str, fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut asked = Significant {
        size: 10,
        shard_size: None,
        min_doc_count: 3,
        shard_min_doc_count: 0,
        heuristic: Heuristic::default(),
        background: None,
        picks: None,
        hint: None,
        texts: (name == text::NAME).then(Texts::default),
    };
    let count = |field: &Field, least: i64, why: &str| {
        let refused = |cause| refused(name, field, field.value.pos, cause);
        let count = whole(field).ok_or_else(|| mistyped(name, field))?;
        let count = count.map_err(refused)?;
        if count < least {
            let why = format!("{why}. Found [{count}] in [{called}]");
            return Err(refused(IndexError::illegal_argument(why)));
        }
        Ok(count.unsigned_abs())
    };
    let size = |count: u64| usize::try_from(count).unwrap_or(usize::MAX);
    for field in fields {
        match field.name.as_str() {
            "size" => asked.size = size(count(field, 1, "[size] must be greater than 0")?),
            "shard_size" => {
                let count = count(field, 1, "[shardSize] must be greater than  0")?;
                asked.shard_size = Some(size(count));
            }
            "min_doc_count" => {
                let why = "[minDocCount] must be greater than or equal to 0";
                asked.min_doc_count = count(field, 0, why)?;
            }
            "shard_min_doc_count" => {
                let why = "[shardMinDocCount] must be greater than or equal to 0";
                asked.shard_min_doc_count = count(field, 0, why)?;
            }
            "background_filter" => {
                let Kind::Object(_) = &field.value.kind else {
                    return Err(mistyped(name, field));
                };
                let parsed = query::parse(&field.value).map_err(|cause| {
                    let pos = cause.position().unwrap_or(field.value.pos);
                    refused(name, field, pos, cause)
                })?;
                asked.background = Some(parsed);
            }
            "include" | "exclude" => asked.picks = include::parse(name, asked.picks.take(), field)?,
            "execution_hint" if asked.texts.is_none() => {
                asked.hint = Some(body::text(name, field)?);
            }
            _ if of_text(name, asked.texts.as_mut(), field)? => {}
            _ => asked.heuristic = Heuristic::parse(field)?.ok_or_else(|| unknown(name, field))?,
        }
    }
    Ok(AggKind::Significant(Box::new(asked)))
}

/// Reads `field` into `texts` if it is a parameter that only a `significant_text` has.
fn of_text(name: &str, texts: Option<&mut Texts>, field: &Field) -> Result<bool, IndexError> {
    let Some(texts) = texts else {
        return Ok(false);
    };
    match field.name.as_str() {
        "source_fields" => {
            let names = match &field.value.kind {
                Kind::Array(items) => items.as_slice(),
                Kind::String(_) => std::slice::from_ref(&field.value),
                _ => return Err(mistyped(name, field)),
            };
            let names = names.iter().map(|item| match item.to_value() {
                Value::String(text) => text,
                other => other.to_string(),
            });
            texts.fields = Some(names.collect());
        }
        "filter_duplicate_text" => texts.drops_copies = flag(name, field)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `field`, which is neither a parameter nor a heuristic.
fn unknown(agg: &str, field: &Field) -> IndexError {
    let (name, pos) = (&field.name, field.value.pos);
    let cause = IndexError::of(
        ErrorKind::NamedObjectNotFoundException,
        format!("[{}:{}] unknown field [{name}]", pos.line, pos.col),
    );
    let what = format!("unknown field [{name}]");
    IndexError::x_content(field.pos, agg, &what, Some(cause.clone())).rooted_in(cause)
}

/// What a shard, or all of them, found.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Found {
    /// How many documents are in the bucket that the aggregation is in.
    pub documents: u64,
    /// And in the background; none on a shard without the field.
    pub background: Option<u64>,
    pub buckets: Keyed,
    /// How many documents of the background have each value.
    pub counts: BTreeMap<Key, u64>,
    /// What `filter_duplicate_text` has seen, while the search runs.
    #[serde(skip)]
    copies: Copies,
    /// Whether the text of a document could not be read.
    #[serde(skip)]
    is_unread: bool,
}

impl Found {
    /// Adds `other`, what another shard found.
    pub(super) fn merge(&mut self, other: Self, agg: &Agg) {
        let Some(background) = other.background else {
            return;
        };
        self.background = Some(self.background.unwrap_or(0) + background);
        self.documents += other.documents;
        for (key, bucket) in other.buckets.into_sorted() {
            if breaker::tripped() {
                return;
            }
            let same = self.buckets.bucket(key, || Bucket::new(&agg.subs, false));
            same.merge(bucket, agg);
        }
        for (key, count) in other.counts {
            *self.counts.entry(key).or_default() += count;
        }
    }
}

/// Adds `docs` to what a shard `found`.
pub(super) fn collect(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    found: &mut Found,
    docs: &[DocId],
) {
    found.documents += u64::try_from(docs.len()).unwrap_or(u64::MAX);
    if let AggKind::Significant(asked) = &agg.kind
        && let Some(texts) = &asked.texts
    {
        return text::collect(texts, agg, plan, reader, found, docs);
    }
    block::keyed(agg, plan, reader, &mut found.buckets, docs);
}

pub mod background;
pub mod heuristic;
pub mod text;

#[cfg(test)]
mod tests;
