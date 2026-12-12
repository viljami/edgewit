//! The collector of a shard's hits: counts every match, keeps the best `from + size` by the sort (after
//! `search_after`), and the best score (ADR 0008).

use std::{cmp::Ordering, sync::Arc};

use tantivy::{
    DocAddress, DocId, Score, SegmentOrdinal, SegmentReader,
    collector::{Collector, SegmentCollector},
};

use super::sort::{Key, SegmentKeys, SortField};

/// One hit before its document is fetched.
#[derive(Debug, Clone)]
pub struct Hit {
    pub keys: Vec<Key>,
    pub score: Score,
    pub address: DocAddress,
    /// Its doc id across the shard, the last tie-breaker.
    pub global: u64,
    /// Which target (index) of the search it is from, for ties across indices.
    pub target: usize,
}

#[derive(Debug, Default)]
pub struct Collected {
    pub hits: Vec<Hit>,
    pub total: u64,
    pub max_score: Option<Score>,
}

/// What a shard's collector keeps.
pub struct TopHits {
    pub fields: Arc<Vec<SortField>>,
    /// How many hits to keep.
    pub keep: usize,
    pub after: Option<Arc<Vec<Key>>>,
    pub scoring: bool,
    pub index: Arc<str>,
    pub target: usize,
    /// The first global doc id of each segment.
    pub bases: Arc<Vec<u64>>,
}

/// Orders hits by their keys, then by target and doc id.
#[must_use]
pub fn order(fields: &[SortField], a: &Hit, b: &Hit) -> Ordering {
    compare_keys(fields, &a.keys, &b.keys)
        .then(a.target.cmp(&b.target))
        .then(a.global.cmp(&b.global))
}

fn compare_keys(fields: &[SortField], a: &[Key], b: &[Key]) -> Ordering {
    fields
        .iter()
        .zip(a.iter().zip(b))
        .map(|(field, (a, b))| field.compare(a, b))
        .find(|ordering| ordering.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// Keeps the best `keep` of `hits`, sorted.
pub fn best(fields: &[SortField], hits: &mut Vec<Hit>, keep: usize) {
    hits.sort_by(|a, b| order(fields, a, b));
    hits.truncate(keep);
}

impl Collector for TopHits {
    type Fruit = Collected;
    type Child = SegmentHits;

    fn for_segment(
        &self,
        ordinal: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> tantivy::Result<SegmentHits> {
        let base = self.bases.get(ordinal as usize).copied().unwrap_or(0);
        Ok(SegmentHits {
            keys: SegmentKeys::open(&self.fields, reader)?,
            fields: Arc::clone(&self.fields),
            keep: self.keep,
            after: self.after.clone(),
            index: Arc::clone(&self.index),
            target: self.target,
            ordinal,
            base,
            collected: Collected::default(),
        })
    }

    fn requires_scoring(&self) -> bool {
        self.scoring
    }

    fn merge_fruits(&self, fruits: Vec<Collected>) -> tantivy::Result<Collected> {
        let mut merged = Collected::default();
        for fruit in fruits {
            merged.total += fruit.total;
            merged.max_score = max(merged.max_score, fruit.max_score);
            merged.hits.extend(fruit.hits);
        }
        best(&self.fields, &mut merged.hits, self.keep);
        Ok(merged)
    }
}

fn max(a: Option<Score>, b: Option<Score>) -> Option<Score> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

pub struct SegmentHits {
    keys: SegmentKeys,
    fields: Arc<Vec<SortField>>,
    keep: usize,
    after: Option<Arc<Vec<Key>>>,
    index: Arc<str>,
    target: usize,
    ordinal: SegmentOrdinal,
    base: u64,
    collected: Collected,
}

impl SegmentCollector for SegmentHits {
    type Fruit = Collected;

    fn collect(&mut self, doc: DocId, score: Score) {
        self.collected.total += 1;
        self.collected.max_score = max(self.collected.max_score, Some(score));
        if self.keep == 0 {
            return;
        }
        let global = self.base + u64::from(doc);
        let keys = self
            .keys
            .keys(&self.fields, doc, global, score, &self.index);
        if let Some(after) = &self.after
            && compare_keys(&self.fields, &keys, after) != Ordering::Greater
        {
            return;
        }
        self.collected.hits.push(Hit {
            keys,
            score,
            address: DocAddress::new(self.ordinal, doc),
            global,
            target: self.target,
        });
        if self.collected.hits.len() >= self.keep.saturating_mul(2).max(64) {
            best(&self.fields, &mut self.collected.hits, self.keep);
        }
    }

    fn harvest(mut self) -> Collected {
        best(&self.fields, &mut self.collected.hits, self.keep);
        self.collected
    }
}
