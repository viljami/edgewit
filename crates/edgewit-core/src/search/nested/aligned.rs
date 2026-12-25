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
        column::{Columns, Test, each::Tests, objects::Objects},
        compile::{Context, tested},
        minimum::minimum_should_match,
        query::{Bool, Query},
    },
    stop::Pace,
};
use plain::plain;
use proven::Proven;
use texts::{Opened, Texts};
use words::Words;
use worth::{Reading, Worth};

pub mod objects;
pub mod plain;
mod proven;
mod texts;
mod words;
mod worth;

/// What the inner query asks of an object.
enum Check {
    Every,
    /// One of the tests of a field.
    Value(usize, Vec<Test>),
    /// One of the keywords of a field that a query looks for.
    Words(usize, Words),
    /// Words of a text, by its place in [`Texts`].
    Text(usize),
    All(Vec<Self>),
    Any(Vec<Self>),
    /// At least so many of them.
    Least(usize, Vec<Self>),
    Not(Box<Self>),
}

/// The inner query of a `nested` query that columns can answer.
pub struct Plan {
    /// The fields it reads.
    pub fields: Vec<String>,
    texts: Texts,
    /// What a matching object meets, and then each `should` clause that counts for its score.
    checks: Vec<Check>,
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
    let counts_objects = is_scored && weighed::words(ctx, nested).1;
    let ctx = &Context {
        nesting: Nesting {
            counts_objects,
            ..ctx.nesting
        },
        ..*ctx
    };
    let mut known = Known::default();
    let mut checks = vec![check(ctx, &nested.path, &nested.query, &mut known)?];
    if is_scored && !known.texts.is_empty() && !counts_objects && weighed::counts_all(ctx) {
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
    let Known { fields, texts } = known;
    Some(Plan {
        fields,
        texts,
        checks,
        worth,
    })
}

/// What the checks of a plan read.
#[derive(Default)]
struct Known {
    fields: Vec<String>,
    texts: Texts,
}

impl Known {
    /// The place of `field` among those read.
    fn place(&mut self, field: &str) -> usize {
        let place = self.fields.iter().position(|known| known == field);
        place.unwrap_or_else(|| {
            self.fields.push(field.to_owned());
            self.fields.len() - 1
        })
    }
}

fn check(ctx: &Context<'_>, path: &str, query: &Query, known: &mut Known) -> Option<Check> {
    let mut all = |queries: &[Query]| -> Option<Vec<Check>> {
        let checks = queries.iter().map(|query| check(ctx, path, query, known));
        checks.collect()
    };
    match query {
        Query::MatchAll { .. } => Some(Check::Every),
        Query::MatchNone => Some(Check::Any(Vec::new())),
        Query::Ids { values, .. } if values.is_empty() => Some(Check::Any(Vec::new())),
        Query::DisMax { queries, .. } => all(queries).map(Check::Any),
        Query::ConstantScore { filter, .. } => check(ctx, path, filter, known),
        Query::Bool(bool) => {
            let mut every = all(&bool.must)?;
            every.extend(all(&bool.filter)?);
            let should = all(&bool.should)?;
            match least(bool) {
                0 => {}
                _ if should.is_empty() => return None,
                1 => every.push(Check::Any(should)),
                least => every.push(Check::Least(least, should)),
            }
            if !bool.must_not.is_empty() {
                every.push(Check::Not(Box::new(Check::Any(all(&bool.must_not)?))));
            }
            Some(Check::All(every))
        }
        _ => {
            let is_own = |field| levels(ctx.mappings, "", field).last() == Some(&path);
            if let Some(field) = texts::field(ctx, query) {
                return is_own(field).then(|| known.texts.place(ctx, query).map(Check::Text))?;
            }
            if let Some((field, words)) = words::of(ctx, query) {
                return is_own(field).then(|| Check::Words(known.place(field), words));
            }
            let (field, tests) = tested::tests(ctx, query)?;
            is_own(field).then(|| Check::Value(known.place(field), tests))
        }
    }
}

/// How many `should` clauses of `bool` must match.
fn least(bool: &Bool) -> usize {
    match &bool.minimum_should_match {
        Some(spec) => minimum_should_match(spec, bool.should.len()),
        None => {
            usize::from(bool.must.is_empty() && bool.filter.is_empty() && !bool.should.is_empty())
        }
    }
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
        let scores = objects.map(|object| {
            let is_met = |check: usize| met[check] >> object & 1 == 1;
            let of_text = |text: usize| segment.texts[text].score(object);
            self.worth.score(&is_met, &of_text)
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
            objects,
            columns,
            texts: plan.texts.open(reader).map_err(std::io::Error::other)?,
        })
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
