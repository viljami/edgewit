//! Skipping for several clauses, as Lucene's `MaxScoreBulkScorer` and `BlockMaxConjunctionScorer` do: the documents
//! go by in windows, and in each window every clause's score is bounded by its blocks' bounds there (see
//! [`impacts`](super::super::impacts)), or by its weight when it has none.
//!
//! - When any clause may match (`OR`), the clauses whose bounds together cannot beat the threshold only add to the
//!   score of a document another clause found, and only while it can still win.
//! - When every clause must match (`AND`), a window whose bounds together cannot beat the threshold is skipped.
//!
//! Scores are summed exactly as [`TextScorer`](super::TextScorer) sums them, so the hits are the same.

use std::sync::Arc;

use tantivy::{DocId, TERMINATED};

use super::super::{
    Norms, f32_of,
    impacts::{Block, Scoring},
    int_to_byte4,
};
use super::ClauseDocs;

/// Documents per window when no clause has blocks to set one.
const WINDOW: DocId = 4096;

/// One clause and the blocks of its term, if it is a single term with blocks.
pub struct Bounded {
    pub docs: ClauseDocs,
    pub blocks: Option<Arc<Vec<Block>>>,
}

struct Lane {
    docs: ClauseDocs,
    /// Each block's last document and score bound; empty when the weight bounds every score.
    bounds: Vec<(DocId, f32)>,
    /// The bound in the current window.
    max: f32,
    /// The score at the document being scored, when the clause matches it.
    score: Option<f32>,
    /// Whether the clause is still to be read for that document, so only its bound is known.
    pending: bool,
}

impl Lane {
    /// The index of the block holding `doc`.
    fn block(&self, doc: DocId) -> usize {
        self.bounds.partition_point(|&(last, _)| last < doc)
    }

    /// The bound of the clause's scores in `start..=end`.
    fn bound(&self, start: DocId, end: DocId) -> f32 {
        if self.docs.doc > end {
            return 0.0;
        }
        if self.bounds.is_empty() {
            return self.docs.weight;
        }
        let mut max = 0.0_f32;
        for &(last, bound) in &self.bounds[self.block(start)..] {
            max = max.max(bound);
            if last >= end {
                break;
            }
        }
        max
    }
}

/// The documents where any clause (`all` false) or every clause (`all` true) matches, each passed to `callback` when
/// its score beats the threshold `callback` last returned (starting from `threshold`).
pub fn run(
    clauses: Vec<Bounded>,
    all: bool,
    norms: Option<&Norms>,
    cache: &[f32; 256],
    mut threshold: f32,
    callback: &mut dyn FnMut(DocId, f32) -> f32,
) {
    let mut lanes: Vec<Lane> = clauses
        .into_iter()
        .map(|clause| {
            let scoring = Scoring {
                weight: clause.docs.weight,
                norms,
                cache,
            };
            let bounds = clause.blocks.map_or_else(Vec::new, |blocks| {
                blocks
                    .iter()
                    .map(|block| (block.last, scoring.score(block.max_freq, block.min_length)))
                    .collect()
            });
            Lane {
                docs: clause.docs,
                bounds,
                max: 0.0,
                score: None,
                pending: false,
            }
        })
        .collect();
    let mut rarest: Vec<usize> = (0..lanes.len()).collect();
    rarest.sort_by_key(|&index| lanes[index].docs.size_hint());
    let mut window = Window {
        lanes: &mut lanes,
        norms,
        cache,
        order: Vec::new(),
        rarest,
    };
    loop {
        let docs = window.lanes.iter().map(|lane| lane.docs.doc);
        // Every clause must match, so nothing matches before the furthest one.
        let start = if all { docs.max() } else { docs.min() }.unwrap_or(TERMINATED);
        if start == TERMINATED {
            return;
        }
        let end = window.end(start);
        for lane in window.lanes.iter_mut() {
            lane.max = lane.bound(start, end);
        }
        if all {
            window.all(start, end, &mut threshold, callback);
        } else {
            window.any(end, &mut threshold, callback);
        }
        for lane in window.lanes.iter_mut() {
            lane.docs.seek(end + 1);
        }
    }
}

struct Window<'a> {
    lanes: &'a mut [Lane],
    norms: Option<&'a Norms>,
    cache: &'a [f32; 256],
    /// Lane indexes by their bound, smallest first.
    order: Vec<usize>,
    /// Lane indexes by their documents, fewest first: the rarest clause leads when every clause must match.
    rarest: Vec<usize>,
}

impl Window<'_> {
    /// The window from `start`: up to the end of the shortest block holding `start`.
    fn end(&self, start: DocId) -> DocId {
        self.lanes
            .iter()
            .filter(|lane| lane.docs.doc != TERMINATED && !lane.bounds.is_empty())
            .filter_map(|lane| lane.bounds.get(lane.block(start)).map(|&(last, _)| last))
            .min()
            .unwrap_or_else(|| start.saturating_add(WINDOW))
            .min(TERMINATED - 1)
    }

    /// Scores the documents in the window's `..=end` where any clause matches.
    fn any(
        &mut self,
        end: DocId,
        threshold: &mut f32,
        callback: &mut dyn FnMut(DocId, f32) -> f32,
    ) {
        self.order = (0..self.lanes.len()).collect();
        let lanes = &*self.lanes;
        self.order
            .sort_by(|&left, &right| lanes[left].max.total_cmp(&lanes[right].max));
        let mut optional = self.optional(*threshold);
        loop {
            if optional == self.order.len() {
                return;
            }
            let Some(doc) = self.order[optional..]
                .iter()
                .map(|&index| self.lanes[index].docs.doc)
                .min()
                .filter(|&doc| doc <= end)
            else {
                return;
            };
            if let Some(score) = self.score_any(doc, optional, *threshold)
                && score > *threshold
            {
                *threshold = callback(doc, score);
                optional = self.optional(*threshold);
            }
            for &index in &self.order[optional..] {
                if self.lanes[index].docs.doc == doc {
                    self.lanes[index].docs.seek(doc + 1);
                }
            }
        }
    }

    /// How many of the weakest clauses cannot beat `threshold` together, so only add to others' documents.
    fn optional(&mut self, threshold: f32) -> usize {
        self.clear();
        let mut count = 0;
        for &index in &self.order {
            self.lanes[index].pending = true;
            if self.total() > threshold {
                break;
            }
            count += 1;
        }
        self.clear();
        count
    }

    /// The score of `doc`, which a clause after the first `optional` matches; `None` when it cannot beat
    /// `threshold`.
    fn score_any(&mut self, doc: DocId, optional: usize, threshold: f32) -> Option<f32> {
        let norm_inverse = self.norm_inverse(doc);
        self.clear();
        for (rank, &index) in self.order.iter().enumerate() {
            let lane = &mut self.lanes[index];
            if rank < optional {
                lane.pending = true;
            } else if lane.docs.doc == doc {
                lane.score = Some(lane.docs.score(norm_inverse));
            }
        }
        for &index in self.order[..optional].iter().rev() {
            if self.total() <= threshold {
                return None;
            }
            let lane = &mut self.lanes[index];
            lane.pending = false;
            if lane.docs.seek(doc) == doc {
                lane.score = Some(lane.docs.score(norm_inverse));
            }
        }
        Some(self.total())
    }

    /// Scores the documents in `start..=end` where every clause matches, unless their bounds cannot beat the
    /// threshold together.
    fn all(
        &mut self,
        start: DocId,
        end: DocId,
        threshold: &mut f32,
        callback: &mut dyn FnMut(DocId, f32) -> f32,
    ) {
        self.clear();
        for lane in self.lanes.iter_mut() {
            lane.pending = true;
        }
        let bound = self.total();
        self.clear();
        let mut target = start;
        while bound > *threshold {
            let mut agreed = true;
            for &index in &self.rarest {
                let doc = self.lanes[index].docs.seek(target);
                if doc > target {
                    target = doc;
                    agreed = false;
                }
            }
            if target > end {
                return;
            }
            if agreed {
                let norm_inverse = self.norm_inverse(target);
                for lane in self.lanes.iter_mut() {
                    lane.score = Some(lane.docs.score(norm_inverse));
                }
                let score = self.total();
                if score > *threshold {
                    *threshold = callback(target, score);
                }
                target += 1;
            }
        }
    }

    fn clear(&mut self) {
        for lane in self.lanes.iter_mut() {
            lane.score = None;
            lane.pending = false;
        }
    }

    fn norm_inverse(&self, doc: DocId) -> f32 {
        let length = self.norms.map_or(0, |norms| norms.first(doc));
        self.cache[usize::from(int_to_byte4(length))]
    }

    /// The matching clauses' scores, and the bounds of those still pending, summed in clause order as
    /// [`TextScorer`](super::TextScorer) sums scores: each bound is at least its score and rounding keeps the order,
    /// so the total bounds the score exactly.
    fn total(&self) -> f32 {
        f32_of(
            self.lanes
                .iter()
                .map(|lane| {
                    if lane.pending {
                        lane.max
                    } else {
                        lane.score.unwrap_or(0.0)
                    }
                })
                .map(f64::from)
                .sum(),
        )
    }
}

#[cfg(test)]
mod tests;
