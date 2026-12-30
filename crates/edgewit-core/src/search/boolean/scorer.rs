//! The matches of a `bool` query in a segment.

use tantivy::{DocId, DocSet, Score, TERMINATED, query::Scorer};

use super::{
    align,
    lazy::{Judge, is_at, is_lazy},
};
use crate::{search::bm25::f32_of, stop::Pace};

/// A `bool` query's matches in one segment, found one at a time as the collector asks: a collector that stops early
/// stops the clauses too.
pub struct SumBoolScorer {
    /// Whether some of its clauses are [`lazy`].
    pub has_lazy: bool,
    pub must: Vec<Box<dyn Scorer>>,
    pub filter: Vec<Box<dyn Scorer>>,
    pub must_not: Vec<Box<dyn Scorer>>,
    pub should: Vec<Box<dyn Scorer>>,
    pub minimum: usize,
    pub doc: DocId,
    pub score: Score,
}

impl SumBoolScorer {
    fn is_required(&self) -> bool {
        !(self.must.is_empty() && self.filter.is_empty())
    }

    /// Whether every required clause that is [`lazy`], or else every one of the others, matches `doc`.
    fn requires(&mut self, doc: DocId, lazy: bool) -> bool {
        let mut required = self.must.iter_mut().chain(&mut self.filter);
        required.all(|scorer| is_lazy(scorer.as_ref()) != lazy || is_at(scorer.as_mut(), doc))
    }

    /// Moves to the first match at or after `target`, with its score.
    pub fn next_from(&mut self, mut target: DocId) -> DocId {
        let required = self.is_required();
        let mut pace = Pace::default();
        loop {
            // The next candidate: every required clause matches it, or else some `should` clause does.
            let doc = if required {
                conjunction(&mut self.must, &mut self.filter, self.has_lazy, target)
            } else {
                self.should
                    .iter_mut()
                    .map(|scorer| align(scorer.as_mut(), target))
                    .min()
                    .unwrap_or(TERMINATED)
            };
            if doc == TERMINATED || pace.late() {
                self.doc = TERMINATED;
                return TERMINATED;
            }
            target = doc + 1;
            if (!self.has_lazy || self.requires(doc, true)) && self.takes(doc) {
                return doc;
            }
        }
    }

    /// Whether `doc`, which the required clauses match, is a match, with its score.
    fn takes(&mut self, doc: DocId) -> bool {
        let mut must_not = self.must_not.iter_mut();
        if must_not.any(|scorer| is_at(scorer.as_mut(), doc)) {
            return false;
        }
        let (mut matched, mut optional) = (0, 0.0);
        for scorer in &mut self.should {
            if is_at(scorer.as_mut(), doc) {
                matched += 1;
                optional += f64::from(scorer.score());
            }
        }
        if matched < self.minimum {
            return false;
        }
        let optional = (matched > 0).then(|| f32_of(optional));
        self.score = if self.is_required() {
            let must = self.must.iter_mut();
            let req = f32_of(must.fold(0.0, |sum, scorer| sum + f64::from(scorer.score())));
            optional.map_or(req, |opt| req + opt)
        } else {
            optional.unwrap_or(0.0)
        };
        self.doc = doc;
        true
    }
}

impl Judge for SumBoolScorer {
    fn next_from(&mut self, target: DocId) -> DocId {
        self.next_from(target)
    }

    fn is_match(&mut self, doc: DocId) -> bool {
        self.requires(doc, false) && self.requires(doc, true) && self.takes(doc)
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn score(&mut self) -> Score {
        self.score
    }

    fn size_hint(&self) -> u32 {
        DocSet::size_hint(self)
    }
}

impl DocSet for SumBoolScorer {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.next_from(self.doc + 1)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.doc >= target {
            return self.doc;
        }
        self.next_from(target)
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        let required = self
            .must
            .iter()
            .chain(&self.filter)
            .map(DocSet::size_hint)
            .min();
        required.unwrap_or_else(|| {
            self.should
                .iter()
                .map(DocSet::size_hint)
                .fold(0, u32::saturating_add)
        })
    }
}

impl Scorer for SumBoolScorer {
    fn score(&mut self) -> Score {
        self.score
    }
}

/// The first document at or after `target` that every scorer of `must` and `filter` matches. Of those that are lazy, it asks
/// the first if there are no others.
fn conjunction(
    must: &mut [Box<dyn Scorer>],
    filter: &mut [Box<dyn Scorer>],
    has_lazy: bool,
    mut target: DocId,
) -> DocId {
    let mut pace = Pace::default();
    let all = || must.iter().chain(filter.iter());
    let is_led = has_lazy && all().all(|scorer| is_lazy(scorer.as_ref()));
    loop {
        if pace.late() {
            return TERMINATED;
        }
        let mut agreed = true;
        for (at, scorer) in must.iter_mut().chain(filter.iter_mut()).enumerate() {
            if has_lazy && is_lazy(scorer.as_ref()) && !(is_led && at == 0) {
                continue;
            }
            let doc = align(scorer.as_mut(), target);
            if doc > target {
                target = doc;
                agreed = false;
            }
        }
        if agreed || target == TERMINATED {
            return target;
        }
    }
}
