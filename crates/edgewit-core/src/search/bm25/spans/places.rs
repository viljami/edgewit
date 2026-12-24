//! The places of a span in the documents of a segment.

use tantivy::{
    DocId, DocSet, SegmentReader, TERMINATED,
    postings::{Postings, SegmentPostings},
    schema::{Field, IndexRecordOption},
};

use super::Placed;
use crate::{
    search::spans::{found::Found, part::Part},
    stop::Pace,
};

/// A word in a segment; `None` when the segment does not have it.
type Docs = Option<Box<SegmentPostings>>;

/// A [`Part`] in a segment.
pub struct Places(Part<Docs>);

impl Places {
    pub fn open(
        reader: &SegmentReader,
        field: Field,
        part: &Part<Placed>,
    ) -> tantivy::Result<Self> {
        let index = reader.inverted_index(field)?;
        let part = part.map(&mut |word: &Placed| -> tantivy::Result<Docs> {
            let option = IndexRecordOption::WithFreqsAndPositions;
            Ok(index.read_postings(&word.term, option)?.map(Box::new))
        });
        Ok(Self(part?))
    }

    /// The first document at or after `target` that may hold the span: it has the words.
    pub fn seek(&mut self, target: DocId) -> DocId {
        seek(&mut self.0, target)
    }

    /// How many documents may hold the span, at most.
    pub fn size_hint(&self) -> u32 {
        size_hint(&self.0)
    }

    /// Where the span is in `doc`, which is not before the one that [`Places::seek`] went to.
    pub fn found(&mut self, doc: DocId) -> Vec<Found<()>> {
        self.0.found(&mut |word| {
            let Some(postings) = word else {
                return Vec::new();
            };
            if at_or_after(postings, doc) != doc {
                return Vec::new();
            }
            let mut positions = Vec::new();
            postings.positions(&mut positions);
            let words = positions.into_iter();
            words.map(|position| Found::word(position, ())).collect()
        })
    }
}

fn at_or_after(postings: &mut SegmentPostings, target: DocId) -> DocId {
    if postings.doc() < target {
        postings.seek(target);
    }
    postings.doc()
}

fn seek(part: &mut Part<Docs>, target: DocId) -> DocId {
    match part {
        Part::Word(None) => TERMINATED,
        Part::Word(Some(postings)) => at_or_after(postings, target),
        Part::Any(parts) => {
            let docs = parts.iter_mut().map(|part| seek(part, target));
            docs.min().unwrap_or(TERMINATED)
        }
        Part::Near { parts, .. } => meet(parts, target),
        Part::Containing(parts) | Part::Within(parts) => meet(&mut parts[..], target),
        Part::Not(parts, ..) => seek(&mut parts[0], target),
        Part::First(part, _) | Part::As(_, part) => seek(part, target),
        Part::Gap(_) => target,
    }
}

fn size_hint(part: &Part<Docs>) -> u32 {
    let fewest = |parts: &[Part<Docs>]| parts.iter().map(size_hint).min().unwrap_or(0);
    match part {
        Part::Word(postings) => postings.as_ref().map_or(0, DocSet::size_hint),
        Part::Any(parts) => {
            let hints = parts.iter().map(size_hint);
            hints.fold(0, u32::saturating_add)
        }
        Part::Near { parts, .. } => fewest(parts),
        Part::Containing(parts) | Part::Within(parts) => fewest(&parts[..]),
        Part::Not(parts, ..) => size_hint(&parts[0]),
        Part::First(part, _) | Part::As(_, part) => size_hint(part),
        Part::Gap(_) => u32::MAX,
    }
}

/// The first document at or after `target` that every one of `parts` is at.
fn meet(parts: &mut [Part<Docs>], mut target: DocId) -> DocId {
    let mut pace = Pace::default();
    loop {
        let next = parts
            .iter_mut()
            .filter(|part| !matches!(part, Part::Gap(_)))
            .fold(target, |target, part| seek(part, target));
        if next == target || next == TERMINATED {
            return next;
        }
        if pace.late() {
            return TERMINATED;
        }
        target = next;
    }
}
