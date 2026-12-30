//! Where a [`Source`] is in the documents of a segment: Lucene's `IntervalIterator`s, which go from one place to the next
//! by their starts. A place that has another one in it is left out.

use tantivy::{DocId, SegmentReader, TERMINATED, schema::Field};

use self::{
    any::Any,
    block::Block,
    changed::{Beside, Extended, MaxGaps},
    ordered::Ordered,
    related::{Differing, Related},
    repeat::Repeat,
    unordered::Unordered,
    word::Word,
};
use super::source::Source;
use crate::stop::Pace;

mod any;
mod block;
mod changed;
mod ordered;
mod related;
mod repeat;
mod unordered;
mod word;

/// The start and the end of the place after the last one.
pub const NO_MORE: i32 = i32::MAX;

/// The places of a source, first by document, then in the document.
pub trait Places: Send {
    /// The first document at or after `target` that may have a place.
    fn seek(&mut self, target: DocId) -> DocId;

    /// Goes before the first place of `doc`, which [`Self::seek`] gave.
    fn enter(&mut self, doc: DocId);

    /// Goes to the next place, and gives its start.
    fn next(&mut self) -> i32;

    /// The first position of the place; `-1` before the first place.
    fn start(&self) -> i32;

    /// The last position of the place.
    fn end(&self) -> i32;

    /// How many positions of the place none of its words is at.
    fn gaps(&self) -> i32;

    /// How many positions of the place count as those of its words.
    fn width(&self) -> i32 {
        width(self.start(), self.end())
    }

    /// How many documents may have a place, at most.
    fn size_hint(&self) -> u32;
}

pub type Boxed = Box<dyn Places>;

/// Positions near the end of what an `i32` holds wrap around, as in Java.
pub fn width(start: i32, end: i32) -> i32 {
    end.wrapping_sub(start).wrapping_add(1)
}

/// The places of `source` in the field at `path`; `None` when the segment has none.
///
/// # Errors
///
/// Any tantivy failure.
pub fn open(
    source: &Source,
    reader: &SegmentReader,
    text: Field,
    path: &str,
) -> tantivy::Result<Option<Boxed>> {
    let open = |source: &Source| open(source, reader, text, path);
    let every = |all: &[Source]| -> tantivy::Result<Option<Vec<Boxed>>> {
        let mut parts = Vec::with_capacity(all.len());
        for source in all {
            let Some(part) = open(source)? else {
                return Ok(None);
            };
            parts.push(part);
        }
        Ok(Some(parts))
    };
    let some = |parts: Vec<Boxed>| -> Option<Boxed> {
        (!parts.is_empty()).then(|| Box::new(Any::new(parts)) as Boxed)
    };
    Ok(match source {
        Source::Nothing => None,
        Source::Word(word) => {
            Word::open(reader, text, path, word)?.map(|word| Box::new(word) as Boxed)
        }
        Source::Words { words, .. } => {
            let mut parts: Vec<Boxed> = Vec::with_capacity(words.len());
            for word in words.iter() {
                if let Some(word) = Word::open(reader, text, path, word)? {
                    parts.push(Box::new(word));
                }
            }
            some(parts)
        }
        Source::Any(all) => {
            let mut parts = Vec::with_capacity(all.len());
            for source in all {
                parts.extend(open(source)?);
            }
            some(parts)
        }
        Source::Block(all) => every(all)?.map(|parts| Box::new(Block::new(parts)) as Boxed),
        Source::Ordered(all) => every(all)?.map(|parts| Box::new(Ordered::new(parts)) as Boxed),
        Source::Unordered(all) => every(all)?.map(|parts| Box::new(Unordered::new(parts)) as Boxed),
        Source::Repeat { source, times, .. } => {
            open(source)?.map(|part| Box::new(Repeat::new(part, *times)) as Boxed)
        }
        Source::MaxGaps(most, source) => {
            open(source)?.map(|part| Box::new(MaxGaps::new(part, *most)) as Boxed)
        }
        Source::Chosen(choice, source) => open(source)?.map(|part| choice.among(part, reader)),
        Source::Extended(source, before, after) => {
            open(source)?.map(|part| Box::new(Extended::new(part, *before, *after)) as Boxed)
        }
        Source::Beside(source, side) => {
            open(source)?.map(|part| Box::new(Beside::new(part, *side)) as Boxed)
        }
        Source::Fixed(field, source) => super::places::open(source, reader, text, field)?,
        Source::Related(relation, of, to) => {
            let Some(of) = open(of)? else {
                return Ok(None);
            };
            let differs = relation.is_negative();
            match open(to)? {
                None if differs => Some(of),
                None => None,
                Some(to) if differs => Some(Box::new(Differing::new(*relation, of, to))),
                Some(to) => Some(Box::new(Related::new(*relation, of, to))),
            }
        }
    })
}

/// The first document at or after `target` that each of `parts` may have a place in.
fn seek_all(parts: &mut [Boxed], mut target: DocId) -> DocId {
    let mut pace = Pace::default();
    loop {
        let next = parts.iter_mut().fold(target, |target, part| {
            if target == TERMINATED {
                target
            } else {
                part.seek(target)
            }
        });
        if next == target || next == TERMINATED {
            return next;
        }
        if pace.late() {
            return TERMINATED;
        }
        target = next;
    }
}

fn enter_all(parts: &mut [Boxed], doc: DocId) {
    for part in parts {
        part.enter(doc);
    }
}

fn fewest(parts: &[Boxed]) -> u32 {
    let hints = parts.iter().map(|part| part.size_hint());
    hints.min().unwrap_or(0)
}
