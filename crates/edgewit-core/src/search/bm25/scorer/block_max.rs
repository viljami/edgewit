//! Skipping for several clauses that any may match (`OR`), as Lucene's `MaxScoreBulkScorer` does: the documents go
//! by in windows, and in each window every clause's score is bounded by its blocks' bounds there (see
//! [`impacts`](super::super::impacts)), or by its weight when it has none. The clauses whose bounds together cannot
//! beat the threshold only add to the score of a document another clause found, and only while it can still win.
//!
//! When every clause must match, the postings intersection costs more than the scoring, and skipping windows did
//! not pay for itself on the benchmark's logs, so those queries score every match.
//!
//! Within a window the scores of the other clauses are added up clause by clause ([`Sums`]). A sum of `f32` scores in
//! `f64` is the same in any order, unless one is some hundred million times another, so the hits are those of
//! [`TextScorer`](super::TextScorer).

use std::sync::Arc;

use tantivy::{DocId, TERMINATED};

use super::super::{
    Norms, f32_of,
    impacts::{Block, Scoring},
    int_to_byte4,
};
use super::{ClauseDocs, Sums};
use crate::stop;

/// Documents per window when no clause has blocks to set one.
const WINDOW: DocId = 4096;

/// The fewest documents of a window for each clause past the second.
const PER_CLAUSE: DocId = 64;

/// One clause and the blocks of each of its terms that has them. A phrase occurs in a document at most as often as
/// each of its terms, so every term's bound also bounds the phrase, and the clause takes the smallest.
pub struct Bounded {
    pub docs: ClauseDocs,
    pub blocks: Vec<Arc<Vec<Block>>>,
}

struct Lane {
    docs: ClauseDocs,
    /// Each block's last document and score bound; empty when the weight bounds every score.
    bounds: Vec<(DocId, f32)>,
    /// The first of `bounds` that the current window reaches.
    at: usize,
    /// The bound in the current window.
    max: f32,
}

impl Lane {
    fn new(clause: Bounded, norms: Option<&Norms>, cache: &[f32; 256]) -> Self {
        let scoring = Scoring {
            weight: clause.docs.weight,
            norms,
            cache,
        };
        let score = |block: &Block| (block.last, scoring.score(block.max_freq, block.min_length));
        let lists = clause.blocks.iter();
        Self {
            bounds: tightest(lists.map(|list| list.iter().map(score).collect()).collect()),
            docs: clause.docs,
            at: 0,
            max: 0.0,
        }
    }

    /// The last document of the block that holds `start`, which is no earlier than the last one asked for.
    fn block_end(&mut self, start: DocId) -> Option<DocId> {
        let rest = self.bounds.get(self.at..)?;
        self.at += rest.iter().take_while(|&&(last, _)| last < start).count();
        self.bounds.get(self.at).map(|&(last, _)| last)
    }

    /// The bound of the clause's scores up to `end`, from where [`Self::block_end`] was asked.
    fn bound(&self, end: DocId) -> f32 {
        if self.docs.doc > end {
            return 0.0;
        }
        if self.bounds.is_empty() {
            return self.docs.weight;
        }
        let mut max = 0.0_f32;
        for &(last, bound) in &self.bounds[self.at..] {
            max = max.max(bound);
            if last >= end {
                break;
            }
        }
        max
    }
}

/// The documents before `max_doc` where any clause matches, each passed to `callback` when its score beats the
/// threshold `callback` last returned (starting from `threshold`).
pub fn run(
    clauses: Vec<Bounded>,
    max_doc: DocId,
    norms: Option<&Norms>,
    cache: &[f32; 256],
    mut threshold: f32,
    callback: &mut dyn FnMut(DocId, f32) -> f32,
) {
    let lanes = clauses.into_iter();
    let mut window = Window {
        lanes: lanes
            .map(|clause| Lane::new(clause, norms, cache))
            .collect(),
        norms,
        cache,
        order: Vec::new(),
        below: Vec::new(),
        sums: Sums::new(),
    };
    let mut start = 0;
    loop {
        // Clauses that were skipped are still behind.
        let next = window.lanes.iter().map(|lane| lane.docs.doc).min();
        start = next.unwrap_or(TERMINATED).max(start);
        if start >= max_doc || stop::now() {
            return;
        }
        let end = window.end(start);
        window.bound(end);
        window.any(start, end, &mut threshold, callback);
        start = end + 1;
    }
}

/// The smallest of several terms' bounds, as one list of each stretch's last document and bound. It ends where the
/// first list ends: past that, a term is missing, so the clause matches nothing.
fn tightest(mut lists: Vec<Vec<(DocId, f32)>>) -> Vec<(DocId, f32)> {
    if lists.len() < 2 {
        return lists.pop().unwrap_or_default();
    }
    let mut at = vec![0; lists.len()];
    let mut merged = Vec::new();
    loop {
        let mut last = TERMINATED;
        let mut bound = f32::MAX;
        for (list, &index) in lists.iter().zip(&at) {
            let Some(&(end, found)) = list.get(index) else {
                return merged;
            };
            last = last.min(end);
            bound = bound.min(found);
        }
        merged.push((last, bound));
        for (list, index) in lists.iter().zip(&mut at) {
            if list[*index].0 == last {
                *index += 1;
            }
        }
    }
}

struct Window<'a> {
    lanes: Vec<Lane>,
    norms: Option<&'a Norms>,
    cache: &'a [f32; 256],
    /// Lane indexes by their bound, smallest first.
    order: Vec<usize>,
    /// What the first of `order` add at most: none, one, two and so on.
    below: Vec<f64>,
    sums: Sums,
}

impl Window<'_> {
    /// The window from `start`: up to the end of the shortest block holding `start`, but with many clauses no shorter
    /// than what it costs to look at each of them.
    fn end(&mut self, start: DocId) -> DocId {
        let least = DocId::try_from(self.lanes.len()).map_or(WINDOW, |count| {
            count
                .saturating_sub(2)
                .saturating_mul(PER_CLAUSE)
                .min(WINDOW)
        });
        let ends = self.lanes.iter_mut();
        ends.filter_map(|lane| {
            lane.block_end(start)
                .filter(|_| lane.docs.doc != TERMINATED)
        })
        .min()
        .unwrap_or_else(|| start.saturating_add(WINDOW))
        .max(start.saturating_add(least))
        .min(TERMINATED - 1)
    }

    /// Bounds every clause in the window up to `end`.
    fn bound(&mut self, end: DocId) {
        for lane in &mut self.lanes {
            lane.max = lane.bound(end);
        }
        let lanes = &self.lanes;
        self.order.clear();
        self.order.extend(0..lanes.len());
        self.order
            .sort_by(|&left, &right| lanes[left].max.total_cmp(&lanes[right].max));
        self.below.clear();
        self.below.push(0.0);
        let mut sum = 0.0;
        for &index in &self.order {
            sum += f64::from(lanes[index].max);
            self.below.push(sum);
        }
    }

    /// Scores the documents in `start..=end` where any clause matches.
    fn any(
        &mut self,
        mut start: DocId,
        end: DocId,
        threshold: &mut f32,
        callback: &mut dyn FnMut(DocId, f32) -> f32,
    ) {
        loop {
            let optional = self.optional(*threshold);
            let mut leading = self.order[optional..].to_vec();
            // Clause by clause as they came, as the sums elsewhere.
            leading.sort_unstable();
            for &index in &leading {
                self.lanes[index].docs.seek(start);
            }
            let firsts = leading.iter().map(|&index| self.lanes[index].docs.doc);
            let Some(base) = firsts.min().filter(|&doc| doc <= end) else {
                return;
            };
            start = base.saturating_add(Sums::LONGEST).min(end + 1);
            self.sums.start(base, start);
            for index in leading {
                let docs = &mut self.lanes[index].docs;
                docs.read(start, self.norms, &mut self.sums, |docs, length| {
                    docs.score(self.cache[usize::from(length)])
                });
            }
            let mut from = base;
            while let Some((doc, sum)) = self.sums.next(from) {
                if let Some(score) = self.whole(doc, sum, optional, *threshold) {
                    *threshold = callback(doc, score);
                }
                from = doc + 1;
            }
            if start > end {
                return;
            }
        }
    }

    /// How many of the weakest clauses cannot beat `threshold` together, so only add to others' documents.
    fn optional(&self, threshold: f32) -> usize {
        let beats = self.below[1..]
            .iter()
            .position(|&sum| f32_of(sum) > threshold);
        beats.unwrap_or(self.order.len())
    }

    /// The score of `doc`, for which the clauses after the first `optional` add up to `sum`; `None` when it does not beat
    /// `threshold`.
    fn whole(&mut self, doc: DocId, mut sum: f64, optional: usize, threshold: f32) -> Option<f32> {
        let mut norm_inverse = None;
        for rank in (0..optional).rev() {
            if f32_of(sum + self.below[rank + 1]) <= threshold {
                return None;
            }
            let docs = &mut self.lanes[self.order[rank]].docs;
            if docs.seek(doc) == doc {
                let norms = self.norms;
                let inverse = *norm_inverse.get_or_insert_with(|| {
                    let length = norms.map_or(0, |norms| norms.first(doc));
                    self.cache[usize::from(int_to_byte4(length))]
                });
                sum += f64::from(docs.score(inverse));
            }
        }
        Some(f32_of(sum)).filter(|&score| score > threshold)
    }
}

#[cfg(test)]
mod tests;
