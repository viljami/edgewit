//! The collector of a shard's hits: counts every match, keeps the best `from + size` by the sort (after
//! `search_after`), and the best score (ADR 0008). Once it holds `from + size` hits, a document that sorts after the
//! last of them is dropped before its other sort keys are read.

use std::{
    cmp::Ordering,
    collections::BTreeSet,
    ops::{Bound, Range},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use tantivy::{
    COLLECT_BLOCK_BUFFER_LEN, DocAddress, DocId, DocSet, Score, SegmentOrdinal, SegmentReader,
    TERMINATED,
    collector::{Collector, SegmentCollector},
    fastfield::AliveBitSet,
    query::{Scorer, Weight},
};

use super::{
    collapse::groups::{Groups, SegmentGroups},
    column::Test,
    hybrid::gathered::Legs,
    request::Missing,
    sort::{Key, SegmentKeys, SortField, SortKind},
};

use crate::{
    aggs::values::Key as Group,
    stop::{self, Pace},
};

mod by_blocks;
mod by_ords;
pub mod gate;

/// How many documents one value-range lookup of a sort column covers.
const BLOCK: DocId = 4096;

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
    /// The rescorers whose window it was in, one bit each.
    pub rescored: u32,
    /// The group of a `collapse` it is in, of which only the best hit is kept.
    pub group: Option<Group>,
}

#[derive(Debug, Default)]
pub struct Collected {
    pub hits: Vec<Hit>,
    pub total: u64,
    pub max_score: Option<Score>,
    /// Whether the shard stopped at `terminate_after`.
    pub stopped: bool,
    /// For a `hybrid`, which of the hits each query keeps.
    pub legs: Option<Legs>,
}

/// What is known of the scores of the matches before there are any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scores {
    /// Every match scores the same, as a `constant_score`-like query gives it.
    Same,
    Ordered,
    /// One may be a `NaN`, which only a script gives: it beats no threshold, but its match counts.
    Unordered,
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
    /// The shard's place among every shard the search reads, for `_shard_doc`: its target number on one node, its
    /// place over every node in a cluster.
    pub place: usize,
    /// The first global doc id of each segment.
    pub bases: Arc<Vec<u64>>,
    pub scores: Scores,
    /// Whether the index keeps its documents in the order of the sort (`index.sort`).
    pub sorted: bool,
    /// How many matches must be counted before a segment may stop early; `u64::MAX` to count every one.
    pub count: u64,
    /// The matches counted by the segments already collected, so a later segment stops as soon as it holds its
    /// hits once the shard has counted `count`, as Lucene's shared total-hits threshold does.
    pub counted: Arc<AtomicU64>,
    /// The groups of a `collapse`.
    pub groups: Option<Arc<Groups>>,
}

impl TopHits {
    /// Whether the query may skip matches that cannot enter the hits: they are sorted by score alone, best first, and
    /// nothing else needs every match. When every match scores the same, stopping early (see
    /// [`Self::in_doc_order`]) does better.
    fn prunable(&self) -> bool {
        self.scoring
            && self.scores == Scores::Ordered
            && self.keep > 0
            && self.after.is_none()
            && by_score(&self.fields)
    }

    /// Whether matches arrive in the sort's own order, so the first `keep` of a segment are its best: the sort only
    /// has `_doc` ascending, and `_score` when every match scores the same, or it is the index's own.
    fn in_doc_order(&self) -> bool {
        self.sorted
            || self.fields.iter().all(|field| match field.kind {
                SortKind::Score => self.scores == Scores::Same,
                SortKind::Doc | SortKind::ShardDoc => !field.spec.descending,
                _ => false,
            })
    }
}

/// Whether the hits are sorted by score alone, best first.
fn by_score(fields: &[SortField]) -> bool {
    matches!(fields, [field] if field.kind == SortKind::Score && field.spec.descending)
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

/// Keeps the best `keep` of `hits`, sorted, one of each group.
pub fn best(fields: &[SortField], hits: &mut Vec<Hit>, keep: usize) {
    hits.sort_by(|a, b| order(fields, a, b));
    let mut seen = BTreeSet::new();
    hits.retain(|hit| hit.group.clone().is_none_or(|group| seen.insert(group)));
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
            keys: SegmentKeys::open(&self.fields, reader, ordinal)?.for_target(self.place),
            fields: Arc::clone(&self.fields),
            keep: self.keep,
            after: self.after.clone(),
            index: Arc::clone(&self.index),
            target: self.target,
            ordinal,
            base,
            collected: Collected::default(),
            worst: None,
            groups: self
                .groups
                .as_ref()
                .map(|groups| SegmentGroups::open(groups, reader))
                .transpose()?,
            max_doc: reader.max_doc(),
            block: None,
            lookup: true,
            ords: None,
        })
    }

    /// Collects as tantivy does, but stops a segment once it holds its best `keep` hits and the shard has counted
    /// `count` matches, when matches arrive in the sort's order: no later match could enter the hits.
    fn collect_segment(
        &self,
        weight: &dyn Weight,
        ordinal: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> tantivy::Result<Collected> {
        let collected = self.collect_rest(weight, ordinal, reader)?;
        self.counted.fetch_add(collected.total, Relaxed);
        Ok(collected)
    }

    fn requires_scoring(&self) -> bool {
        // Without hits to keep, no score is shown.
        self.scoring && self.keep > 0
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

impl TopHits {
    /// Counts the matches from the current one of `scorer` on, until `total` is above `count`.
    fn count_rest(
        scorer: &mut dyn Scorer,
        alive: Option<&AliveBitSet>,
        total: &mut u64,
        count: u64,
    ) {
        let mut docs = [0; COLLECT_BLOCK_BUFFER_LEN];
        let mut pace = Pace::default();
        while *total <= count && !pace.late() {
            let found = scorer.fill_buffer(&mut docs);
            if found == 0 {
                break;
            }
            for doc in &docs[..found] {
                if *total <= count && alive.is_none_or(|alive| alive.is_alive(*doc)) {
                    *total += 1;
                }
            }
        }
    }

    /// How many more matches this segment must count: `count` less those counted before it.
    fn remaining(&self) -> u64 {
        self.count.saturating_sub(self.counted.load(Relaxed))
    }

    fn collect_rest(
        &self,
        weight: &dyn Weight,
        ordinal: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> tantivy::Result<Collected> {
        if let Some(collected) = self.by_blocks(weight, ordinal, reader)? {
            return Ok(collected);
        }
        let count = self.remaining();
        let mut child = self.for_segment(ordinal, reader)?;
        if self.prunable() {
            let alive = reader.alive_bitset();
            let mut pace = Pace::default();
            weight.for_each_pruning(f32::NEG_INFINITY, reader, &mut |doc, score| {
                if alive.is_none_or(|alive| alive.is_alive(doc)) {
                    child.collect(doc, score);
                }
                if pace.late() {
                    return f32::INFINITY;
                }
                child.threshold(count, self.keep)
            })?;
            return Ok(child.harvest());
        }
        let scoring = self.requires_scoring();
        // Without hits to keep, any order will do. The first hits may all be of one group.
        let early = (self.keep == 0 || self.in_doc_order()) && self.groups.is_none();
        // All that a later match changes is the count.
        let counted = early && (self.scores == Scores::Same || !scoring);
        let alive = reader.alive_bitset();
        let mut scorer = weight.scorer(reader, 1.0)?;
        let mut doc = scorer.doc();
        let mut pace = Pace::default();
        while doc != TERMINATED && !pace.late() {
            if alive.is_none_or(|alive| alive.is_alive(doc)) {
                let score = if scoring { scorer.score() } else { 0.0 };
                child.collect(doc, score);
                if early && child.collected.total > count && child.collected.hits.len() >= self.keep
                {
                    break;
                }
                if counted && child.collected.hits.len() >= self.keep {
                    scorer.advance();
                    Self::count_rest(&mut *scorer, alive, &mut child.collected.total, count);
                    break;
                }
            }
            doc = scorer.advance();
        }
        Ok(child.harvest())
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
    /// The keys of the last hit kept, once `keep` hits are kept: a later document must sort before them.
    worst: Option<Vec<Key>>,
    groups: Option<SegmentGroups>,
    max_doc: DocId,
    /// The end of the current block of documents and those of its documents whose first sort value could still be
    /// kept, from the column's value-range lookup; `None` until a block is read or when the column has no lookup.
    block: Option<(DocId, Vec<DocId>)>,
    /// Whether the first sort field may still have a value-range lookup.
    lookup: bool,
    /// Which texts of the first sort field, by their place among the segment's, can still be kept; `None` until the first
    /// document after the last hit kept changes.
    ords: Option<Range<u64>>,
}

impl SegmentHits {
    /// The score a match must beat to matter: none until `count` matches are counted and `keep` hits kept (so the
    /// total stays exact up to `track_total_hits`), then the last hit kept's, which a later match only ties at best.
    fn threshold(&self, count: u64, keep: usize) -> Score {
        if self.collected.total <= count || self.collected.hits.len() < keep {
            return f32::NEG_INFINITY;
        }
        match self.worst.as_ref().and_then(|keys| keys.first()) {
            Some(Key::Score(score)) => *score,
            _ => f32::NEG_INFINITY,
        }
    }

    /// Whether `doc` sorts after the last hit kept on the first sort key alone (or ties it on the only key), so it
    /// cannot be kept; a cheap check that needs no other key.
    fn behind(&mut self, doc: DocId, global: u64, score: Score) -> bool {
        if self.outside_block(doc) || self.outside_ords(doc) {
            return true;
        }
        let (Some(worst), Some(field)) = (&self.worst, self.fields.first()) else {
            return false;
        };
        let first = self
            .keys
            .first_key(&self.fields, doc, global, score, &self.index);
        let only = self.fields.len() == 1;
        matches!(
            (first, worst.first()),
            (Some(first), Some(bar))
                if field.compare(&first, bar) == Ordering::Greater
                    || (only && field.compare(&first, bar) == Ordering::Equal)
        )
    }

    /// Whether `doc`'s first sort value, a number, is past the last hit kept, judged a block of documents at a
    /// time through the column's value-range lookup, which reads values far faster than one document at a time.
    /// Every document sorting before the bound is in the block's list, so a miss can be skipped.
    fn outside_block(&mut self, doc: DocId) -> bool {
        let (true, Some(worst), Some(field)) = (self.lookup, &self.worst, self.fields.first())
        else {
            return false;
        };
        let bound = match worst.first() {
            // The column's lookup knows neither missing values nor ones the sort computes.
            _ if !field.by_best()
                || field.spec.missing != Missing::Last
                || field.spec.numeric_type.is_some() =>
            {
                return false;
            }

            Some(key) if *key != field.missing => key.number(),
            _ => None,
        };
        let Some(bound) = bound else { return false };
        if self.block.as_ref().is_none_or(|(end, _)| doc >= *end) {
            let end = doc.saturating_add(BLOCK).min(self.max_doc);
            let test = if field.spec.descending {
                Test::Between(Bound::Included(bound), Bound::Unbounded)
            } else {
                Test::Between(Bound::Unbounded, Bound::Included(bound))
            };
            let Some(docs) = self
                .keys
                .first_columns()
                .and_then(|columns| columns.by_value(doc..end, &test))
            else {
                // This column has no lookup: stop asking.
                self.lookup = false;
                return false;
            };
            self.block = Some((end, docs));
        }
        self.block
            .as_ref()
            .is_some_and(|(_, docs)| docs.binary_search(&doc).is_err())
    }
}

impl SegmentCollector for SegmentHits {
    type Fruit = Collected;

    fn collect(&mut self, doc: DocId, score: Score) {
        if stop::late() {
            return;
        }
        self.collected.total += 1;
        self.collected.max_score = max(self.collected.max_score, Some(score));
        // As Lucene, which takes no `NaN` for one of the best scores.
        if self.keep == 0 || score.is_nan() && by_score(&self.fields) {
            return;
        }
        let global = self.base + u64::from(doc);
        if self.behind(doc, global, score) {
            return;
        }
        let keys = self
            .keys
            .keys(&self.fields, doc, global, score, &self.index);
        if let Some(after) = &self.after
            && compare_keys(&self.fields, &keys, after) != Ordering::Greater
        {
            return;
        }
        // Documents come in doc id order, so one that ties the last hit kept sorts after it.
        if let Some(worst) = &self.worst
            && compare_keys(&self.fields, &keys, worst) != Ordering::Less
        {
            return;
        }
        self.collected.hits.push(Hit {
            keys,
            score,
            address: DocAddress::new(self.ordinal, doc),
            global,
            target: self.target,
            rescored: 0,
            group: self.groups.as_mut().map(|groups| groups.of(doc)),
        });
        if self.collected.hits.len() >= self.keep.saturating_mul(2).max(64) {
            best(&self.fields, &mut self.collected.hits, self.keep);
            // Fewer are left when several were of one group: any later one may be kept then.
            let last = self
                .keep
                .checked_sub(1)
                .and_then(|last| self.collected.hits.get(last));
            self.worst = last.map(|hit| hit.keys.clone());
            self.ords = None;
        }
    }

    fn harvest(mut self) -> Collected {
        best(&self.fields, &mut self.collected.hits, self.keep);
        if let Some(groups) = &self.groups {
            for hit in &mut self.collected.hits {
                hit.group = hit.group.take().map(|group| groups.named(group));
            }
        }
        self.collected
    }
}
