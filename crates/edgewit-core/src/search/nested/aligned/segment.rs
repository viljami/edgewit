//! A segment as a plan reads it.

use std::{ops::Range, sync::Arc};

use num_traits::AsPrimitive;
use tantivy::{DocId, SegmentReader};

use super::{Plan, check::Check, proven::Proven, texts::Opened, told_objects};
use crate::{
    error::IndexError,
    search::{
        column::{Columns, each::Tests, objects::Objects},
        compile::Context,
        function_score::leaf::{Leaf, Values},
        nested::{MOST_OBJECTS, levels},
    },
};

/// The objects of a plan in a segment.
pub struct Segment {
    /// Its objects, when the documents tell how many they have (ADR 0277). The columns are then those of the objects.
    pub objects: Option<Arc<Objects>>,
    /// Without them, of which documents the columns can tell.
    pub proven: Vec<Proven>,
    pub columns: Vec<Columns>,
    pub texts: Vec<Opened>,
    /// The checks, with their tests as this segment has them.
    pub checks: Vec<Resolved>,
    /// The functions on the values of the objects.
    pub functions: Vec<Leaf>,
    /// The objects of the plans inside, and which of them are in each object of this one (ADR 0281).
    pub inside: Vec<(Arc<Objects>, Segment)>,
}

/// A [`Check`] on one segment.
pub enum Resolved {
    Every,
    Value(usize, Tests),
    Text(usize),
    All(Vec<Self>),
    Any(Vec<Self>),
    /// At least so many of them.
    Least(usize, Vec<Self>),
    Not(Box<Self>),
    /// An object that is in it meets the plan at this place among those inside.
    Inside(usize),
}

impl Segment {
    /// `None` when the segment does not tell which values, functions or objects are whose, and the plan needs it.
    pub fn open(
        plan: &Plan,
        ctx: &Context<'_>,
        path: &str,
        reader: &SegmentReader,
    ) -> Result<Option<Self>, IndexError> {
        Self::opened(plan, ctx, path, reader).map_err(|err| std::io::Error::other(err).into())
    }

    /// The same, with tantivy's failures.
    pub fn opened(
        plan: &Plan,
        ctx: &Context<'_>,
        path: &str,
        reader: &SegmentReader,
    ) -> tantivy::Result<Option<Self>> {
        let fields = &plan.fields;
        let (objects, columns) = Self::columns(fields, ctx, path, reader)?;
        let is_alone = levels(ctx.mappings, "", path).len() == 1 && plan.inside.is_empty();
        let (mut functions, mut inside) = (Vec::new(), Vec::new());
        if let Some(objects) = &objects {
            for (function, _) in &plan.functions {
                let Some(leaf) = function.open(&Values::Objects(reader, objects))? else {
                    return Ok(None);
                };
                functions.push(leaf);
            }
            for inner in &plan.inside {
                let levels: Vec<&str> = inner.levels.iter().map(String::as_str).collect();
                let path = levels.last().copied().unwrap_or_default();
                let between = Objects::between(reader, &levels)?;
                let opened = Self::opened(&inner.plan, ctx, path, reader)?;
                let (Some(between), Some(opened)) = (between, opened) else {
                    return Ok(None);
                };
                inside.push((between, opened));
            }
        } else if !is_alone || !plan.functions.is_empty() {
            return Ok(None);
        }
        let proven = fields.iter().filter(|_| objects.is_none());
        let checks = plan.checks.iter().map(|check| resolved(check, &columns));
        Ok(Some(Self {
            proven: proven.map(|field| Proven::of(reader, field)).collect(),
            checks: checks.collect::<tantivy::Result<_>>()?,
            functions,
            objects,
            columns,
            texts: plan.texts.open(reader)?,
            inside,
        }))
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

    /// Goes to `doc`, after those before it: false when its texts, or the objects inside, do not tell what is asked.
    pub fn go(&self, doc: DocId) -> bool {
        self.texts.iter().all(|text| text.go(doc).is_some())
            && self.inside.iter().all(|(_, inside)| {
                let count = inside.count(doc);
                count.is_some_and(|count| count <= MOST_OBJECTS) && inside.go(doc)
            })
    }

    /// The first object of `doc`, when the documents tell.
    pub fn first(&self, doc: DocId) -> DocId {
        self.objects
            .as_ref()
            .map_or(0, |objects| objects.inside(doc).start)
    }

    /// Which objects of the plan inside, at `place`, are in the object at `at` of `doc`: their places in the document.
    pub fn inside(&self, place: usize, doc: DocId, at: usize) -> Range<usize> {
        let (between, inside) = &self.inside[place];
        let at: DocId = at.as_();
        places_in(between, self.first(doc) + at, inside.first(doc))
    }

    /// How many objects `doc` has, or `None` when nothing tells.
    pub fn count(&self, doc: DocId) -> Option<usize> {
        if let Some(objects) = &self.objects {
            return Some(objects.inside(doc).len());
        }
        let counts = self.columns.iter().map(|columns| columns.count(doc));
        let counts = counts.chain(self.texts.iter().filter_map(|text| text.go(doc)));
        counts.max().filter(|count| *count > 0)
    }

    /// Which of the objects of `doc` meet `check`, a bit for each; `every` has one for each there is.
    pub fn met(&self, check: &Resolved, doc: DocId, every: u64) -> u64 {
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
            Resolved::Inside(place) => {
                let (_, inside) = &self.inside[*place];
                let Some(count @ 1..) = inside.count(doc) else {
                    return 0;
                };
                let all = u64::MAX >> (64 - count);
                let met = inside.met(&inside.checks[0], doc, all) & all;
                let objects = (0..MOST_OBJECTS).filter(|object| every >> object & 1 == 1);
                objects.fold(0, |around, object| {
                    let mut inside = self.inside(*place, doc, object);
                    let is_met = met != 0 && inside.any(|place| met >> place & 1 == 1);
                    around | u64::from(is_met) << object
                })
            }
        }
    }
}

/// The places of what is in `object`, counted from `first`.
pub fn places_in(between: &Objects, object: DocId, first: DocId) -> Range<usize> {
    let inside = between.inside(object);
    (inside.start - first).as_()..(inside.end - first).as_()
}

pub fn resolved(check: &Check, columns: &[Columns]) -> tantivy::Result<Resolved> {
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
        Check::Inside(place) => Resolved::Inside(*place),
        Check::Not(check) => Resolved::Not(Box::new(resolved(check, columns)?)),
    })
}
