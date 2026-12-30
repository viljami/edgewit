//! The documents of a segment that match a query on a derived field, some looked at ahead of those that are asked for.

use std::{collections::VecDeque, sync::Arc};

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    fastfield::AliveBitSet,
    query::{Scorer, Weight},
};

use super::{Asked, Known};
use crate::{
    error::IndexError,
    search::{boolean::lazy::Judge, derived::OnDocuments},
    stop,
};

/// The most documents whose values are put into one index.
const MOST: usize = 512;

/// The most bytes of them, and of what is remembered.
const BYTES: usize = 1 << 20;

/// How many different values are remembered.
const REMEMBERED: usize = 10_000;

/// The matches that were found before anyone asked for them.
#[derive(Default)]
struct Ahead {
    matches: VecDeque<(DocId, Score)>,
    /// The documents that were looked at.
    from: DocId,
    until: DocId,
    /// What went wrong with the document at `until`. It counts once the search gets there.
    failed: Option<IndexError>,
    /// How many documents to look at next.
    next: usize,
}

/// The documents of a segment that match.
pub(super) struct Reading {
    asked: Arc<Asked>,
    values: OnDocuments,
    filter: Option<Box<dyn Scorer>>,
    alive: Option<AliveBitSet>,
    end: DocId,
    doc: DocId,
    score: Score,
    boost: Score,
    known: Known,
    ahead: Ahead,
}

impl Reading {
    /// The documents of a segment that `filter`, if there is one, lets through.
    pub(super) fn of(
        asked: &Arc<Asked>,
        filter: Option<&dyn Weight>,
        reader: &SegmentReader,
        boost: Score,
    ) -> tantivy::Result<Self> {
        Ok(Self {
            values: asked.field.on(reader),
            filter: filter
                .map(|filter| filter.scorer(reader, 1.0))
                .transpose()?,
            alive: reader.alive_bitset().cloned(),
            end: reader.max_doc(),
            doc: 0,
            score: 0.0,
            boost: asked.boost * boost,
            known: Known::new(),
            ahead: Ahead::default(),
            asked: Arc::clone(asked),
        })
    }

    /// The first document from `doc` on that may match.
    fn candidate(&mut self, mut doc: DocId) -> DocId {
        while doc < self.end {
            if let Some(filter) = &mut self.filter {
                if filter.doc() < doc {
                    filter.seek(doc);
                }
                doc = filter.doc();
            }
            let alive = self.alive.as_ref();
            if doc < self.end && alive.is_some_and(|alive| alive.is_deleted(doc)) {
                doc += 1;
                continue;
            }
            break;
        }
        doc.min(self.end)
    }

    /// Looks at the documents from `start` on, some more each time.
    fn look(&mut self, start: DocId) {
        let most = self.ahead.next.clamp(1, MOST);
        self.ahead = Ahead {
            from: start,
            until: start,
            next: most * 8,
            ..Ahead::default()
        };
        let mut read: Vec<(DocId, String)> = Vec::new();
        let mut bytes = 0;
        while read.len() < most && bytes < BYTES {
            let doc = self.candidate(self.ahead.until);
            self.ahead.until = doc;
            if doc >= self.end || stop::late() {
                self.ahead.until = self.end;
                break;
            }
            match self.values.indexed(doc) {
                Ok(values) => {
                    let source = self.asked.source(values);
                    bytes += source.len();
                    read.push((doc, source));
                }
                Err(error) => {
                    self.ahead.failed = Some(error);
                    break;
                }
            }
            self.ahead.until = doc + 1;
        }
        if let Err(error) = self.learn(&read) {
            self.ahead.until = start;
            self.ahead.failed = Some(error);
            return;
        }
        for (doc, source) in read {
            if let Some(Some(score)) = self.known.get(&source) {
                self.ahead.matches.push_back((doc, *score));
            }
        }
    }

    /// Asks the query about the documents in `read` that no other had the values of.
    fn learn(&mut self, read: &[(DocId, String)]) -> Result<(), IndexError> {
        if self.known.len() > REMEMBERED {
            self.known.clear();
        }
        let mut new: Vec<&str> = read.iter().map(|(_, source)| &**source).collect();
        new.retain(|source| !self.known.contains_key(*source));
        new.sort_unstable();
        new.dedup();
        if new.is_empty() {
            return Ok(());
        }
        let found = self.asked.found(&new)?;
        let found = new.into_iter().map(str::to_owned).zip(found);
        self.known.extend(found);
        Ok(())
    }
}

impl Judge for Reading {
    fn next_from(&mut self, target: DocId) -> DocId {
        let mut at = target;
        loop {
            if !(self.ahead.from..self.ahead.until).contains(&at) {
                if at >= self.end {
                    break;
                }
                self.look(at);
            }
            while let Some((doc, score)) = self.ahead.matches.pop_front() {
                if doc >= at {
                    self.doc = doc;
                    self.score = score;
                    self.ahead.from = doc + 1;
                    return doc;
                }
            }
            if let Some(error) = self.ahead.failed.take() {
                stop::fail(error);
                break;
            }
            at = self.ahead.until;
            if stop::now() {
                break;
            }
        }
        self.doc = TERMINATED;
        TERMINATED
    }

    fn is_match(&mut self, doc: DocId) -> bool {
        if self.candidate(doc) != doc || doc >= self.end || stop::late() {
            return false;
        }
        self.doc = doc;
        let mut read = || {
            let source = self.asked.source(self.values.indexed(doc)?);
            self.learn(&[(doc, source.clone())])?;
            Ok(self.known.get(&source).copied().flatten())
        };
        match read() {
            Ok(score) => {
                self.score = score.unwrap_or_default();
                score.is_some()
            }
            Err(error) => {
                stop::fail(error);
                false
            }
        }
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn score(&mut self) -> Score {
        self.score * self.boost
    }

    fn size_hint(&self) -> u32 {
        let filter = self.filter.as_ref();
        filter.map_or(self.end, DocSet::size_hint)
    }
}
