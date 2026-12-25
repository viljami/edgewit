//! `nested` queries answered from columns (ADR 0219). A document's columns hold the values of all its objects, one object
//! after the other. When each object has one value of a field, or none has any, the third value is the third object's
//! ([`proven`] knows of which documents that is so). The inner query then runs on the columns of such a document, and its
//! `_source` stays unread.

use std::sync::Arc;

use tantivy::{DocAddress, DocId, Score, SegmentReader};

use super::{MOST_OBJECTS, Nested, Nesting, ScoreMode, levels, weighed};
use crate::{
    error::IndexError,
    search::{
        column::{Columns, each::Tests, objects::Objects},
        compile::Context,
        function_score::leaf::{Leaf, Source, Values},
    },
    stop::Pace,
};
use check::{Check, Known, check};
use plain::plain;
use proven::Proven;
use texts::{Opened, Texts};
use worth::{At, Reading, Worth};

mod check;
pub mod objects;
pub mod plain;
mod proven;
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
    worth: Worth,
}

/// A segment as a plan reads it.
struct Segment {
    /// Its objects, when the documents tell how many they have (ADR 0277). The columns are then those of the objects.
    objects: Option<Arc<Objects>>,
    /// Without them, of which documents the columns can tell.
    proven: Vec<Proven>,
    columns: Vec<Columns>,
    texts: Vec<Opened>,
    /// The checks, with their tests as this segment has them.
    checks: Vec<Resolved>,
    /// The functions on the values of the objects, or `None` when it is not known which are whose.
    functions: Option<Vec<Leaf>>,
}

/// A [`Check`] on one segment.
enum Resolved {
    Every,
    Value(usize, Tests),
    Text(usize),
    All(Vec<Self>),
    Any(Vec<Self>),
    /// At least so many of them.
    Least(usize, Vec<Self>),
    Not(Box<Self>),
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
    if ctx.nesting.scope.is_some() || levels(ctx.mappings, "", &nested.path).len() != 1 {
        return None;
    }
    let nested = &Nested {
        query: Box::new(plain(ctx, &nested.query)?),
        ..nested.clone()
    };
    let (is_weighed, tell_words) = weighed::words(ctx, nested);
    let counts_objects = is_scored && tell_words;
    let ctx = &Context {
        nesting: Nesting {
            counts_objects,
            ..ctx.nesting
        },
        ..*ctx
    };
    let mut known = Known::default();
    let mut checks = vec![check(ctx, &nested.path, &nested.query, &mut known)?];
    if is_scored
        && is_weighed
        && !known.texts.is_empty()
        && !counts_objects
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
        };
        reading.worth(&nested.query, 1.0)?
    } else {
        Worth::Same(0.0)
    };
    let Known {
        fields,
        texts,
        functions,
    } = known;
    Some(Plan {
        fields,
        texts,
        checks,
        functions,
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
            let segment = Segment::open(self, ctx, &nested.path, reader)?;
            if segment.functions.is_none() {
                unread.extend(docs);
                continue;
            }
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
                if !is_known || segment.texts.iter().any(|text| text.go(doc).is_none()) {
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
        let every = u64::MAX >> (64 - count);
        let mut met = segment
            .checks
            .iter()
            .map(|check| segment.met(check, doc, every) & every);
        let matching = met.next().filter(|matching| *matching != 0)?;
        let met: Vec<u64> = std::iter::once(matching).chain(met).collect();
        let objects = (0..count).filter(|object| matching >> object & 1 == 1);
        let first = segment
            .objects
            .as_ref()
            .map_or(0, |objects| objects.inside(doc).start);
        let scores = objects.map(|place| {
            self.worth.score(&At {
                plan: self,
                segment,
                met: &met,
                place,
                first,
            })
        });
        let scores: Vec<Score> = scores.collect();
        Some(mode.join(scores.into_iter()))
    }
}

impl Segment {
    fn open(
        plan: &Plan,
        ctx: &Context<'_>,
        path: &str,
        reader: &SegmentReader,
    ) -> Result<Self, IndexError> {
        let fields = &plan.fields;
        let opened = Self::columns(fields, ctx, path, reader).map_err(std::io::Error::other)?;
        let (objects, columns) = opened;
        let proven = fields.iter().filter(|_| objects.is_none());
        Ok(Self {
            proven: proven.map(|field| Proven::of(reader, field)).collect(),
            checks: plan
                .checks
                .iter()
                .map(|check| resolved(check, &columns))
                .collect::<tantivy::Result<_>>()
                .map_err(std::io::Error::other)?,
            functions: Self::functions(plan, reader, objects.as_deref())
                .map_err(std::io::Error::other)?,
            objects,
            columns,
            texts: plan.texts.open(reader).map_err(std::io::Error::other)?,
        })
    }

    fn functions(
        plan: &Plan,
        reader: &SegmentReader,
        objects: Option<&Objects>,
    ) -> tantivy::Result<Option<Vec<Leaf>>> {
        let functions = plan.functions.iter();
        functions
            .map(|(function, _)| match objects {
                Some(objects) => function.open(&Values::Objects(reader, objects)),
                None => Ok(None),
            })
            .collect()
    }

    /// The columns of `fields` as the objects at `path` have them, with these; or else as the documents do.
    fn columns(
        fields: &[String],
        ctx: &Context<'_>,
        path: &str,
        reader: &SegmentReader,
    ) -> tantivy::Result<(Option<Arc<Objects>>, Vec<Columns>)> {
        if let Some(objects) = told_objects(ctx, path, reader)? {
            let of_objects = |field: &String| {
                let columns = Columns::open(reader, field)?;
                objects.columns(reader, field, columns)
            };
            let columns = fields.iter().map(of_objects);
            if let Some(columns) = columns.collect::<tantivy::Result<Option<_>>>()? {
                return Ok((Some(objects), columns));
            }
        }
        let columns = fields.iter().map(|field| Columns::open(reader, field));
        Ok((None, columns.collect::<tantivy::Result<_>>()?))
    }

    /// How many objects `doc` has, or `None` when nothing tells.
    fn count(&self, doc: DocId) -> Option<usize> {
        if let Some(objects) = &self.objects {
            return Some(objects.inside(doc).len());
        }
        let counts = self.columns.iter().map(|columns| columns.count(doc));
        let counts = counts.chain(self.texts.iter().filter_map(|text| text.go(doc)));
        counts.max().filter(|count| *count > 0)
    }

    /// Which of the objects of `doc` meet `check`, a bit for each; `every` has one for each there is.
    fn met(&self, check: &Resolved, doc: DocId, every: u64) -> u64 {
        match check {
            Resolved::Every => every,
            Resolved::Value(field, tests) => {
                let columns = &self.columns[*field];
                match &self.objects {
                    Some(objects) => {
                        let objects = objects.inside(doc).take(MOST_OBJECTS).enumerate();
                        objects.fold(0, |met, (place, object)| {
                            met | u64::from(tests.any(columns, object)) << place
                        })
                    }
                    None => tests.met(columns, doc),
                }
            }
            Resolved::Text(text) => self.texts[*text].met(),
            Resolved::All(checks) => checks.iter().fold(every, |met, check| {
                if met == 0 {
                    0
                } else {
                    met & self.met(check, doc, every)
                }
            }),
            Resolved::Any(checks) => {
                let met = checks.iter().map(|check| self.met(check, doc, every));
                met.fold(0, |all, met| all | met)
            }
            Resolved::Least(least, checks) => {
                let met = checks.iter().map(|check| self.met(check, doc, every));
                let met: Vec<u64> = met.collect();
                let is_enough = |object: &u32| {
                    let count = met.iter().filter(|met| *met >> object & 1 == 1).count();
                    count >= *least
                };
                let enough = (0..u64::BITS).filter(is_enough);
                enough.fold(0, |all, object| all | 1 << object)
            }
            Resolved::Not(check) => !self.met(check, doc, every),
        }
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
    Objects::of(reader, path)
}

fn resolved(check: &Check, columns: &[Columns]) -> tantivy::Result<Resolved> {
    let all = |checks: &[Check]| {
        checks
            .iter()
            .map(|check| resolved(check, columns))
            .collect::<tantivy::Result<_>>()
    };
    Ok(match check {
        Check::Every => Resolved::Every,
        Check::Value(field, tests) => Resolved::Value(*field, Tests::of(&columns[*field], tests)),
        Check::Words(field, words) => {
            let columns = &columns[*field];
            Resolved::Value(*field, Tests::of(columns, &[words.in_segment(columns)?]))
        }
        Check::Text(text) => Resolved::Text(*text),
        Check::All(checks) => Resolved::All(all(checks)?),
        Check::Any(checks) => Resolved::Any(all(checks)?),
        Check::Least(least, checks) => Resolved::Least(*least, all(checks)?),
        Check::Not(check) => Resolved::Not(Box::new(resolved(check, columns)?)),
    })
}
