//! `nested` queries answered from columns (ADR 0219). A document's columns hold the values of all its objects, one object
//! after the other. When each object has one value of a field, or none has any, the third value is the third object's
//! ([`proven`] knows of which documents that is so). The inner query then runs on the columns of such a document, and its
//! `_source` stays unread.
//!
//! A `nested` query inside is a plan of its own on the objects inside (ADR 0281).

use std::sync::Arc;

use tantivy::{DocAddress, DocId, Score, SegmentReader};

use super::{MOST_OBJECTS, Nested, Nesting, ScoreMode, levels, weighed};
use crate::{
    error::IndexError,
    search::{column::objects::Objects, compile::Context, function_score::leaf::Source},
    stop::Pace,
};
use check::{Check, Known, check};
use inside::{Inside, Scored};
use plain::plain;
use segment::Segment;
use texts::Texts;
use worth::{At, Reading, Worth};

mod check;
pub mod down;
mod inside;
pub mod objects;
pub mod plain;
mod proven;
mod segment;
mod texts;
mod words;
mod worth;

/// The inner query of a `nested` query that columns can answer.
pub struct Plan {
    /// The fields it reads.
    pub fields: Vec<String>,
    texts: Texts,
    /// What a matching object meets, and then each `should` clause that counts for its score.
    checks: Vec<Check>,
    /// Each with its weight.
    functions: Vec<(Source, Option<f32>)>,
    /// What the objects inside meet.
    inside: Vec<Inside>,
    worth: Worth,
}

/// What the columns told.
pub struct Told {
    /// The documents that match, with the scores of their objects made one.
    pub matches: Vec<(DocAddress, Score)>,
    /// The documents whose objects must be read.
    pub unread: Vec<DocAddress>,
}

/// Documents with their objects that match, a bit for each, and the documents whose objects must be read.
pub type Places = (Vec<(DocAddress, u64)>, Vec<DocAddress>);

/// How columns answer `nested`; `None` when they cannot, or when it has an error.
#[must_use]
pub fn plan(ctx: &Context<'_>, nested: &Nested, is_scored: bool) -> Option<Plan> {
    if ctx.nesting.scope.is_some() || levels(ctx.mappings, "", &nested.path).is_empty() {
        return None;
    }
    let nested = &Nested {
        query: Box::new(plain(ctx, &nested.query)?),
        ..nested.clone()
    };
    let (is_weighed, tell_words) = weighed::words(ctx, nested);
    let ctx = &Context {
        nesting: Nesting {
            counts_objects: is_scored && tell_words,
            ..ctx.nesting
        },
        ..*ctx
    };
    on_objects(ctx, nested, is_scored, is_scored && is_weighed)
}

/// The plan for the inner query of `nested`, which has none that stands for others.
fn on_objects(
    ctx: &Context<'_>,
    nested: &Nested,
    is_scored: bool,
    is_weighed: bool,
) -> Option<Plan> {
    let mut known = Known::default();
    let mut checks = vec![check(ctx, &nested.path, &nested.query, &mut known)?];
    if is_weighed
        && !known.texts.is_empty()
        && !ctx.nesting.counts_objects()
        && weighed::counts_all(ctx)
    {
        // The words of every object count for the scores.
        return None;
    }
    let worth = if is_scored {
        let mut reading = Reading {
            ctx,
            nested,
            known: &mut known,
            checks: &mut checks,
            is_weighed,
        };
        reading.worth(&nested.query, 1.0)?
    } else {
        Worth::Same(0.0)
    };
    let Known {
        fields,
        texts,
        functions,
        inside,
    } = known;
    Some(Plan {
        fields,
        texts,
        checks,
        functions,
        inside,
        worth,
    })
}

impl Plan {
    /// What the columns tell of `parents`, documents in order. Reads the `_source` of those that nothing is known of
    /// yet, and remembers what it learns.
    ///
    /// # Errors
    ///
    /// Any failure to read a column.
    pub fn answer(
        &self,
        ctx: &Context<'_>,
        nested: &Nested,
        parents: &[DocAddress],
    ) -> Result<Told, IndexError> {
        let mut matches = Vec::new();
        let unread = self.each(ctx, nested, parents, &mut |segment, at, count| {
            if let Some(score) = self.score(segment, at.doc_id, count, nested.score_mode) {
                matches.push((at, score));
            }
        })?;
        Ok(Told { matches, unread })
    }

    /// Which objects of each of `parents` match, a bit for each, for the documents where one does; and the documents
    /// whose objects must be read.
    ///
    /// # Errors
    ///
    /// Any failure to read a column.
    pub fn places(
        &self,
        ctx: &Context<'_>,
        nested: &Nested,
        parents: &[DocAddress],
    ) -> Result<Places, IndexError> {
        let mut found = Vec::new();
        let unread = self.each(ctx, nested, parents, &mut |segment, at, count| {
            let every = u64::MAX >> (64 - count);
            let met = segment.met(&segment.checks[0], at.doc_id, every) & every;
            if met != 0 {
                found.push((at, met));
            }
        })?;
        Ok((found, unread))
    }

    /// Calls `visit` with each of `parents` that columns tell of and how many objects it has, and gives the others.
    fn each(
        &self,
        ctx: &Context<'_>,
        nested: &Nested,
        parents: &[DocAddress],
        visit: &mut dyn FnMut(&Segment, DocAddress, usize),
    ) -> Result<Vec<DocAddress>, IndexError> {
        let mut unread = Vec::new();
        let mut pace = Pace::default();
        for docs in parents.chunk_by(|a, b| a.segment_ord == b.segment_ord) {
            let reader = ctx.searcher.segment_reader(docs[0].segment_ord);
            let Some(segment) = Segment::open(self, ctx, &nested.path, reader)? else {
                unread.extend(docs);
                continue;
            };
            for &at in docs {
                if pace.late() {
                    return Ok(unread);
                }
                let doc = at.doc_id;
                if segment
                    .proven
                    .iter()
                    .any(|proven| proven.known(doc).is_none())
                {
                    proven::learn(ctx, nested, self, &segment.proven, &segment.columns, at)?;
                }
                let is_known = segment
                    .proven
                    .iter()
                    .all(|proven| proven.known(doc) == Some(true));
                if !is_known || !segment.go(doc) {
                    unread.push(at);
                    continue;
                }
                match segment.count(doc) {
                    Some(0) => {}
                    Some(count) if count <= MOST_OBJECTS => visit(&segment, at, count),
                    _ => unread.push(at),
                }
            }
        }
        Ok(unread)
    }

    /// The score of `doc`, which has `count` objects, or `None` when none of them matches.
    fn score(&self, segment: &Segment, doc: DocId, count: usize, mode: ScoreMode) -> Option<Score> {
        let scores = self.scores(segment, doc, count);
        (!scores.is_empty()).then(|| mode.join(scores.into_iter().map(|(_, score)| score)))
    }

    /// The objects of `doc`, which has `count`, that match: the place of each, and its score.
    fn scores(&self, segment: &Segment, doc: DocId, count: usize) -> Scored {
        if count == 0 {
            return Vec::new();
        }
        let every = u64::MAX >> (64 - count);
        let mut met = segment
            .checks
            .iter()
            .map(|check| segment.met(check, doc, every) & every);
        let Some(matching) = met.next().filter(|matching| *matching != 0) else {
            return Vec::new();
        };
        let met: Vec<u64> = std::iter::once(matching).chain(met).collect();
        let inside = self.inside.iter().zip(&segment.inside);
        let inside: Vec<Scored> = inside
            .map(|(inside, (_, segment))| inside.scores(segment, doc))
            .collect();
        let objects = (0..count).filter(|object| matching >> object & 1 == 1);
        let first = segment.first(doc);
        let scores = objects.map(|place| {
            let at = At {
                plan: self,
                segment,
                met: &met,
                inside: &inside,
                doc,
                place,
                first,
            };
            (place, self.worth.score(&at))
        });
        scores.collect()
    }
}

/// The objects at `path` in the segment `reader`, when the documents tell how many they have. A user who does not see
/// every field may see fewer.
///
/// # Errors
///
/// Any tantivy failure.
pub fn told_objects(
    ctx: &Context<'_>,
    path: &str,
    reader: &SegmentReader,
) -> tantivy::Result<Option<Arc<Objects>>> {
    if ctx.mappings.restricted.is_some() {
        return Ok(None);
    }
    let levels = levels(ctx.mappings, "", path);
    // One that is in no object of the field around it is none.
    if levels.len() > 1 && Objects::between(reader, &levels)?.is_none() {
        return Ok(None);
    }
    Objects::of(reader, path)
}
