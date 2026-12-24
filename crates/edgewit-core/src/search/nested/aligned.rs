//! `nested` queries answered from columns (ADR 0219). A document's columns hold the values of all its objects, one object
//! after the other. When each object has one value of a field, or none has any, the third value is the third object's
//! ([`proven`] knows of which documents that is so). The inner query then runs on the columns of such a document, and its
//! `_source` stays unread.

use tantivy::{DocAddress, DocId, Score, SegmentReader};

use super::{Nested, ScoreMode, levels};
use crate::{
    error::IndexError,
    search::{
        column::{Columns, Test, each::Tests},
        compile::{Context, tested},
        minimum::minimum_should_match,
        query::{Bool, Query},
    },
    stop::Pace,
};
use proven::Proven;
use worth::{Reading, Worth};

mod proven;
mod worth;

/// What the inner query asks of an object.
enum Check {
    Every,
    /// One of the tests of a field.
    Value(usize, Vec<Test>),
    All(Vec<Self>),
    Any(Vec<Self>),
    Not(Box<Self>),
}

/// The inner query of a `nested` query that columns can answer.
pub struct Plan {
    /// The fields it reads.
    pub fields: Vec<String>,
    /// What a matching object meets, and then each `should` clause that counts for its score.
    checks: Vec<Check>,
    worth: Worth,
}

/// A segment as a plan reads it.
struct Segment {
    proven: Vec<Proven>,
    columns: Vec<Columns>,
    /// The checks, with their tests as this segment has them.
    checks: Vec<Resolved>,
}

/// A [`Check`] on one segment.
enum Resolved {
    Every,
    Value(usize, Tests),
    All(Vec<Self>),
    Any(Vec<Self>),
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
    let mut fields = Vec::new();
    let mut checks = vec![check(ctx, nested, &nested.query, &mut fields)?];
    let worth = if is_scored {
        let mut reading = Reading {
            ctx,
            nested,
            fields: &mut fields,
            checks: &mut checks,
        };
        reading.worth(&nested.query, 1.0)?
    } else {
        Worth::Same(0.0)
    };
    // Without a value, nothing tells how many objects there are.
    (!fields.is_empty()).then_some(Plan {
        fields,
        checks,
        worth,
    })
}

fn check(
    ctx: &Context<'_>,
    nested: &Nested,
    query: &Query,
    fields: &mut Vec<String>,
) -> Option<Check> {
    let mut all = |queries: &[Query]| -> Option<Vec<Check>> {
        let checks = queries
            .iter()
            .map(|query| check(ctx, nested, query, fields));
        checks.collect()
    };
    match query {
        Query::MatchAll { .. } => Some(Check::Every),
        Query::ConstantScore { filter, .. } => check(ctx, nested, filter, fields),
        Query::Bool(bool) => {
            let mut every = all(&bool.must)?;
            every.extend(all(&bool.filter)?);
            let should = all(&bool.should)?;
            match least(bool) {
                0 => {}
                1 if !should.is_empty() => every.push(Check::Any(should)),
                _ => return None,
            }
            if !bool.must_not.is_empty() {
                every.push(Check::Not(Box::new(Check::Any(all(&bool.must_not)?))));
            }
            Some(Check::All(every))
        }
        _ => {
            let (field, tests) = tested::tests(ctx, query)?;
            if levels(ctx.mappings, "", field).last() != Some(&&*nested.path) {
                return None;
            }
            let place = fields.iter().position(|known| known == field);
            let place = place.unwrap_or_else(|| {
                fields.push(field.to_owned());
                fields.len() - 1
            });
            Some(Check::Value(place, tests))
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
            let segment = Segment::open(self, ctx.searcher.segment_reader(docs[0].segment_ord))?;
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
                if !segment
                    .proven
                    .iter()
                    .all(|proven| proven.known(doc) == Some(true))
                {
                    unread.push(at);
                    continue;
                }
                match segment.objects(doc) {
                    Some(count) => visit(&segment, at, count),
                    None => unread.push(at),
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
        let scores = objects.map(|object| self.worth.score(&|check| met[check] >> object & 1 == 1));
        let scores: Vec<Score> = scores.collect();
        Some(mode.join(scores.into_iter()))
    }
}

impl Segment {
    fn open(plan: &Plan, reader: &SegmentReader) -> Result<Self, IndexError> {
        let columns = plan.fields.iter().map(|field| Columns::open(reader, field));
        let columns: Vec<Columns> = columns
            .collect::<Result<_, _>>()
            .map_err(std::io::Error::other)?;
        Ok(Self {
            proven: plan
                .fields
                .iter()
                .map(|field| Proven::of(reader, field))
                .collect(),
            checks: plan
                .checks
                .iter()
                .map(|check| resolved(check, &columns))
                .collect(),
            columns,
        })
    }

    /// How many objects `doc` has, or `None` when it has no value in any of the columns.
    fn objects(&self, doc: DocId) -> Option<usize> {
        let counts = self.columns.iter().map(|columns| columns.count(doc));
        counts.max().filter(|count| *count > 0)
    }

    /// Which of the objects of `doc` meet `check`, a bit for each; `every` has one for each there is.
    fn met(&self, check: &Resolved, doc: DocId, every: u64) -> u64 {
        match check {
            Resolved::Every => every,
            Resolved::Value(field, tests) => tests.met(&self.columns[*field], doc),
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
            Resolved::Not(check) => !self.met(check, doc, every),
        }
    }
}

fn resolved(check: &Check, columns: &[Columns]) -> Resolved {
    let all = |checks: &[Check]| {
        checks
            .iter()
            .map(|check| resolved(check, columns))
            .collect()
    };
    match check {
        Check::Every => Resolved::Every,
        Check::Value(field, tests) => Resolved::Value(*field, Tests::of(&columns[*field], tests)),
        Check::All(checks) => Resolved::All(all(checks)),
        Check::Any(checks) => Resolved::Any(all(checks)),
        Check::Not(check) => Resolved::Not(Box::new(resolved(check, columns))),
    }
}
