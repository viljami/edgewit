//! Which of a query's matches are hits, and when a shard stops: OpenSearch's collectors for `min_score`,
//! `post_filter` and `terminate_after`, from the outermost. A match below `min_score` is neither a hit nor
//! aggregated; one that `post_filter` leaves out is aggregated alone; and the shard stops at the hit after the last
//! that `terminate_after` takes.

use tantivy::{
    DocSet, Searcher, SegmentReader, TERMINATED,
    collector::{Collector, SegmentCollector},
    query::{EnableScoring, Scorer},
};

use super::{Collected, TopHits};
use crate::{
    aggs::Aggregating,
    search::{
        bm25::TextQuery,
        boolean::lazy::is_at,
        compile::Compiled,
        query::{Bool, Query},
    },
    stop::Pace,
};

pub struct Gate {
    pub post_filter: Option<Compiled>,
    pub min_score: Option<f32>,
    pub terminate_after: Option<u64>,
    /// Whether the total is that of every match although the shard stops: Lucene knows it without collecting.
    pub counted: bool,
}

impl Gate {
    /// The hits of `query` that `hits` keeps, with `aggs` over its matches.
    ///
    /// # Errors
    ///
    /// Those of reading the index.
    pub fn search(
        &self,
        searcher: &Searcher,
        query: &Compiled,
        hits: &TopHits,
        aggs: Option<&Aggregating>,
    ) -> tantivy::Result<Collected> {
        let scoring = self.min_score.is_some()
            || hits.requires_scoring()
            || aggs.is_some_and(Aggregating::requires_scoring);
        let plain = EnableScoring::disabled_from_searcher(searcher);
        let weight = query.weight(if scoring {
            EnableScoring::enabled_from_searcher(searcher)
        } else {
            plain
        })?;
        let filter = self
            .post_filter
            .as_ref()
            .map(|filter| filter.weight(plain))
            .transpose()?;
        let mut left = self.terminate_after.unwrap_or(u64::MAX);
        let mut found = Vec::new();
        let mut stopped = false;
        let mut segments: Vec<(u32, &SegmentReader)> =
            (0..).zip(searcher.segment_readers()).collect();
        // The first documents are those written first, whatever order the segments are listed in.
        segments.sort_by_key(|(ordinal, _)| hits.bases.get(*ordinal as usize));
        for (ordinal, reader) in segments {
            if stopped {
                break;
            }
            let mut top = hits.for_segment(ordinal, reader)?;
            let mut aggregating = aggs
                .map(|aggs| aggs.for_segment(ordinal, reader))
                .transpose()?;
            let mut matches = Matches {
                scorer: weight.scorer(reader, 1.0)?,
                filter: filter
                    .as_ref()
                    .map(|filter| filter.scorer(reader, 1.0))
                    .transpose()?,
                reader,
                scoring,
                min_score: self.min_score,
                pace: Pace::default(),
            };
            while let Some((doc, score, is_hit)) = matches.next() {
                if is_hit {
                    if left == 0 {
                        stopped = true;
                        break;
                    }
                    left -= 1;
                    top.collect(doc, score);
                }
                if let Some(aggregating) = &mut aggregating {
                    aggregating.collect(doc, score);
                }
            }
            if let Some(aggregating) = aggregating {
                aggregating.harvest();
            }
            let mut segment = top.harvest();
            if self.counted && reader.num_deleted_docs() == 0 {
                segment.total = u64::from(weight.count(reader)?);
            }
            found.push(segment);
        }
        Ok(Collected {
            stopped,
            ..hits.merge_fruits(found)?
        })
    }
}

/// The matches of a segment with their scores, and whether each is a hit.
struct Matches<'a> {
    scorer: Box<dyn Scorer>,
    filter: Option<Box<dyn Scorer>>,
    reader: &'a SegmentReader,
    scoring: bool,
    min_score: Option<f32>,
    pace: Pace,
}

impl Matches<'_> {
    fn next(&mut self) -> Option<(u32, f32, bool)> {
        loop {
            let doc = self.scorer.doc();
            if doc == TERMINATED || self.pace.late() {
                return None;
            }
            let score = if self.scoring {
                self.scorer.score()
            } else {
                0.0
            };
            self.scorer.advance();
            let alive = self
                .reader
                .alive_bitset()
                .is_none_or(|alive| alive.is_alive(doc));
            if !alive || self.min_score.is_some_and(|least| !reaches(score, least)) {
                continue;
            }
            let filter = self.filter.as_mut();
            let is_hit = filter.is_none_or(|filter| is_at(filter.as_mut(), doc));
            return Some((doc, score, is_hit));
        }
    }
}

/// Whether Lucene counts the matches of `query`, compiled as `compiled`, without collecting them when no document of
/// a segment is deleted: every document, one term, one range of numbers or dates, one field that exists, or a `bool`
/// that is one of these.
#[must_use]
pub fn is_counted(query: &Query, compiled: &Compiled) -> bool {
    let one_term = compiled.downcast_ref::<TextQuery>().is_some_and(
        |text| matches!(text.clauses.as_slice(), [clause] if clause.terms.len() == 1 && clause.others.is_empty()),
    );
    one_term || counted(query)
}

fn counted(query: &Query) -> bool {
    match query {
        Query::MatchAll { .. } | Query::Term { .. } | Query::Range(_) | Query::Exists { .. } => {
            true
        }
        Query::ConstantScore { filter, .. } => counted(filter),
        Query::Bool(bool) => lone(bool).is_some_and(counted),
        _ => false,
    }
}

/// The one clause that decides what `bool` matches.
fn lone(bool: &Bool) -> Option<&Query> {
    let needed: Vec<&Query> = bool
        .must
        .iter()
        .chain(&bool.filter)
        .filter(|clause| !matches!(clause, Query::MatchAll { .. }))
        .collect();
    let excluded: Vec<&Query> = bool.must_not.iter().collect();
    match (
        needed.as_slice(),
        excluded.as_slice(),
        bool.should.as_slice(),
    ) {
        ([one], [], []) | ([], [one], []) => Some(one),
        ([], [], [one]) if bool.must.is_empty() && bool.filter.is_empty() => Some(one),
        _ => None,
    }
}
/// Whether `score` is at least `least`. One that is no number never is.
fn reaches(score: f32, least: f32) -> bool {
    score >= least
}
