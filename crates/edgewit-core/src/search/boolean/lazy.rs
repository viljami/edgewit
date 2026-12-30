//! Clauses that a document is only looked at by once the others match it, such as a script (ADR 0488): Lucene's two-phase
//! iterators. Tantivy has a scorer stand on its first match from the start. One of these goes there only when somebody asks
//! where it is, and [`DocSet::seek_danger`] looks at the document in question alone.

use std::cell::{Cell, RefCell};

use tantivy::{DocId, DocSet, Score, SeekDangerResult, TERMINATED, query::Scorer};

use super::align;

/// What such a scorer says that it costs, to be told from the others.
const LAZY: u64 = u64::MAX;

/// What a scorer finds, one document at a time.
pub trait Judge: Send + 'static {
    /// The first match from `target` on, which it then stands at.
    fn next_from(&mut self, target: DocId) -> DocId;

    /// Whether `doc` is a match, which it then stands at.
    fn is_match(&mut self, doc: DocId) -> bool;

    /// Where it stands.
    fn doc(&self) -> DocId;

    fn score(&mut self) -> Score;

    fn size_hint(&self) -> u32;
}

/// A scorer that stands nowhere until somebody asks where.
pub struct Postponed<J> {
    judge: RefCell<J>,
    /// Where it has to look from; `None` once it stands somewhere.
    from: Cell<Option<DocId>>,
}

impl<J: Judge> Postponed<J> {
    pub fn new(judge: J) -> Self {
        Self {
            judge: RefCell::new(judge),
            from: Cell::new(Some(0)),
        }
    }

    fn go(&mut self, target: DocId) -> DocId {
        self.from.set(None);
        self.judge.get_mut().next_from(target)
    }
}

impl<J: Judge> DocSet for Postponed<J> {
    fn advance(&mut self) -> DocId {
        match self.doc() {
            TERMINATED => TERMINATED,
            doc => self.go(doc + 1),
        }
    }

    fn seek(&mut self, target: DocId) -> DocId {
        match self.from.get() {
            Some(from) => self.go(from.max(target)),
            None => match self.judge.get_mut().doc() {
                doc if doc >= target => doc,
                _ => self.go(target),
            },
        }
    }

    fn seek_danger(&mut self, target: DocId) -> SeekDangerResult {
        let next = self
            .from
            .get()
            .unwrap_or_else(|| self.judge.get_mut().doc());
        if target == TERMINATED || next > target {
            return SeekDangerResult::SeekLowerBound(next.max(target));
        }
        let stands = self.from.get().is_none() && next == target;
        if stands || self.judge.get_mut().is_match(target) {
            self.from.set(None);
            return SeekDangerResult::Found;
        }
        self.from.set(Some(target + 1));
        SeekDangerResult::SeekLowerBound(target + 1)
    }

    fn doc(&self) -> DocId {
        let mut judge = self.judge.borrow_mut();
        match self.from.take() {
            Some(from) => judge.next_from(from),
            None => judge.doc(),
        }
    }

    fn size_hint(&self) -> u32 {
        self.judge.borrow().size_hint()
    }

    fn cost(&self) -> u64 {
        LAZY
    }
}

impl<J: Judge> Scorer for Postponed<J> {
    fn score(&mut self) -> Score {
        self.judge.get_mut().score()
    }
}

/// Whether `scorer` should look only at documents that others match.
pub fn is_lazy(scorer: &dyn Scorer) -> bool {
    scorer.cost() == LAZY
}

/// Whether `scorer`, which never goes back, matches `doc`. It then stands there.
pub fn is_at(scorer: &mut dyn Scorer, doc: DocId) -> bool {
    if is_lazy(scorer) {
        scorer.seek_danger(doc) == SeekDangerResult::Found
    } else {
        align(scorer, doc) == doc
    }
}
