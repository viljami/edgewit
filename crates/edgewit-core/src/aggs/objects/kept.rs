//! `nested` aggregations on the columns of a segment, whose values are those of its objects one after the other (ADR
//! 0277). The aggregations inside are then opened once for the segment, and no document is read. From objects
//! they lead on to those in them, and back (ADR 0281).

use std::{
    cell::Cell,
    sync::{Arc, atomic::Ordering},
};

use tantivy::SegmentReader;

use super::{Inside, Level, Objects, Source, Step, leads_to};
use crate::{
    aggs::{
        computed,
        filter::{self, Matching},
        nested::is_nested,
        plan::Plan,
        reader::Reader,
        request::{Agg, AggKind},
    },
    fields::lookup,
    mapping::{FieldType, Mappings},
    search::{
        column::{self, Columns},
        nested::{
            aligned::{objects::Asked, told_objects},
            levels,
        },
        scripted::Scripted,
    },
};

/// Opens the aggregations inside those of `aggs` that lead from the documents of `level`, the segment `reader`, to
/// objects, where the columns have what they read. The objects of the others are read a block of documents at a time.
///
/// # Errors
///
/// Any tantivy failure.
pub fn open(
    aggs: &[Agg],
    plans: &[Plan],
    readers: &mut [Reader],
    source: &Source,
    level: &Arc<Level>,
    segment: &SegmentReader,
) -> tantivy::Result<()> {
    if source.meta.shown_fields.is_some() || source.meta.masked_fields.is_some() {
        // The user's view of `_source` may have fewer objects.
        return Ok(());
    }
    for ((agg, plan), reader) in aggs.iter().zip(plans).zip(readers) {
        if !is_nested(&agg.kind) {
            open(
                &agg.subs,
                &plan.subs,
                &mut reader.subs,
                source,
                level,
                segment,
            )?;
            continue;
        }
        let (AggKind::Nested(_), Some(path)) = (&agg.kind, &plan.target) else {
            continue;
        };
        let shard = Shard {
            source,
            segment,
            level,
        };
        if let Some(inside) = shard.inside(agg, plan, path, level)? {
            inside.give(reader);
        }
    }
    Ok(())
}

/// A segment of a shard.
struct Shard<'a> {
    source: &'a Source,
    segment: &'a SegmentReader,
    level: &'a Arc<Level>,
}

/// Where a `nested` or `reverse_nested` leads, and the aggregations inside it opened there.
struct Led {
    steps: Vec<Step>,
    subs: Vec<Reader>,
}

impl Led {
    fn give(self, reader: &mut Reader) {
        reader.steps = self.steps;
        reader.subs = self.subs;
        reader.is_kept = true;
    }
}

impl Shard<'_> {
    /// Leads from `outer` to the objects at `path`, for `agg`; `None` when the columns cannot tell what is read there.
    fn inside(
        &self,
        agg: &Agg,
        plan: &Plan,
        path: &str,
        outer: &Arc<Level>,
    ) -> tantivy::Result<Option<Led>> {
        let documents = self.source.documents();
        let levels = levels(documents.mappings, &outer.path, path);
        let mut at = Arc::clone(outer);
        let mut steps = Vec::new();
        for (place, level) in levels.iter().enumerate() {
            if *level != path && !leads_to(&plan.subs, level) {
                continue;
            }
            let link = if at.path.is_empty() {
                told_objects(&documents, level, self.segment)?
            } else {
                let from = levels.iter().position(|level| *level == at.path);
                let mut between = vec![at.path.as_str()];
                between.extend(&levels[from.map_or(0, |from| from + 1)..=place]);
                column::objects::Objects::between(self.segment, &between)?
            };
            let Some(link) = link else {
                return Ok(None);
            };
            at = Arc::new(Level {
                path: (*level).to_owned(),
                segment: None,
                ordinal: self.source.last.fetch_sub(1, Ordering::Relaxed),
                inside: Some(Inside {
                    objects: Objects::Kept(link),
                    outer: at,
                }),
            });
            steps.push(Step::Down(Arc::clone(&at)));
        }
        let subs = self.on(agg, plan, &at)?;
        Ok(subs.map(|subs| Led { steps, subs }))
    }

    /// The aggregations of `agg` on the objects of `level`, or `None` when the columns cannot tell what they read.
    fn on(
        &self,
        agg: &Agg,
        plan: &Plan,
        level: &Arc<Level>,
    ) -> tantivy::Result<Option<Vec<Reader>>> {
        let documents = self.source.documents();
        if !can_read(&agg.subs, &plan.subs, documents.mappings, &level.path) {
            return Ok(None);
        }
        let Some(objects) = told_objects(&documents, &level.path, self.segment)? else {
            return Ok(None);
        };
        let is_lost = Cell::new(false);
        let is_there =
            |field: &str| documents.mappings.nested_scope(field) == Some(level.path.as_str());
        let on_objects = |plan: &Plan, read: &dyn Fn() -> tantivy::Result<Columns>| {
            if !plan.path.is_empty() && !is_there(&plan.path) {
                return Ok(Columns::default());
            }
            let columns = objects.columns(self.segment, &plan.path, read()?)?;
            is_lost.set(is_lost.get() || columns.is_none());
            Ok(columns.unwrap_or_default())
        };
        let columns = |plan: &Plan| on_objects(plan, &|| plan.columns(self.segment));
        let mut subs = Reader::open_on(&agg.subs, &plan.subs, &columns, level.ordinal)?;
        let on = |script: &Scripted| {
            script.on_objects(self.segment, (&level.path, Arc::clone(&objects)))
        };
        let stored = |plan: &Plan| on_objects(plan, &|| plan.stored(self.segment));
        computed::open(&plan.subs, &mut subs, &on, &stored)?;
        let is_open = !is_lost.get() && self.finish(&agg.subs, &plan.subs, &mut subs, level)?;
        Ok(is_open.then_some(subs))
    }

    /// Gives `readers`, those of `aggs` on the objects of `level`, their queries, and opens what leads to other objects or
    /// back to the documents. False when the columns cannot answer that.
    fn finish(
        &self,
        aggs: &[Agg],
        plans: &[Plan],
        readers: &mut [Reader],
        level: &Arc<Level>,
    ) -> tantivy::Result<bool> {
        let documents = self.source.documents();
        for ((agg, plan), reader) in aggs.iter().zip(plans).zip(readers) {
            if is_nested(&agg.kind) {
                let Some(target) = &plan.target else {
                    continue;
                };
                let led = match &agg.kind {
                    AggKind::Nested(_) => self.inside(agg, plan, target, level)?,
                    _ => self.around(agg, plan, target, level)?,
                };
                let Some(led) = led else {
                    return Ok(false);
                };
                led.give(reader);
                continue;
            }
            for query in filter::queries(agg) {
                let asked = Asked::of(&documents, &level.path, query, self.segment);
                let Some(asked) = asked? else {
                    return Ok(false);
                };
                reader.matching.push(Matching::Objects(asked));
            }
            if !self.finish(&agg.subs, &plan.subs, &mut reader.subs, level)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Leads from the objects of `level` back to those at `path`, or to the documents, for `agg`. `None` when the columns
    /// cannot tell what is read there, or when a query has an error.
    fn around(
        &self,
        agg: &Agg,
        plan: &Plan,
        path: &str,
        level: &Arc<Level>,
    ) -> tantivy::Result<Option<Led>> {
        let mut at = Arc::clone(level);
        let mut steps = Vec::new();
        while at.path != path {
            let Some(inside) = &at.inside else {
                break;
            };
            steps.push(Step::Up(Arc::clone(&at)));
            at = Arc::clone(&inside.outer);
        }
        let subs = if at.inside.is_some() {
            self.on(agg, plan, &at)?
        } else {
            self.documents(agg, plan)?
        };
        Ok(subs.map(|subs| Led { steps, subs }))
    }

    /// The aggregations of `agg` on the documents, or `None` when a query has an error.
    fn documents(&self, agg: &Agg, plan: &Plan) -> tantivy::Result<Option<Vec<Reader>>> {
        let (source, level) = (self.source, self.level);
        let mut subs = Reader::open(&agg.subs, &plan.subs, self.segment, level.ordinal, true)?;
        let Ok(weights) = filter::compile(&agg.subs, &source.documents()) else {
            return Ok(None);
        };
        filter::open(&agg.subs, &mut subs, &mut weights.iter(), self.segment)?;
        open(
            &agg.subs,
            &plan.subs,
            &mut subs,
            source,
            level,
            self.segment,
        )?;
        Ok(Some(subs))
    }
}

/// Whether `aggs`, on the objects at `path`, read nothing but the columns of fields, of which theirs have values there. Those
/// that lead elsewhere are asked there.
fn can_read(aggs: &[Agg], plans: &[Plan], mappings: &Mappings, path: &str) -> bool {
    aggs.iter().zip(plans).all(|(agg, plan)| {
        let field = &*plan.path;
        let is_told = mappings.nested_scope(field) == Some(path)
            || !mappings.holds(path, field) && !field.starts_with('_');
        (field.is_empty() || is_told && has_values(mappings, field))
            && match &agg.kind {
                AggKind::Nested(_) | AggKind::ReverseNested(_) => true,
                AggKind::Joined(_) => false,
                _ => can_read(&agg.subs, &plan.subs, mappings, path),
            }
    })
}

/// Whether the column of the field at `path` has a value for each of its values, or the field is not there.
fn has_values(mappings: &Mappings, path: &str) -> bool {
    let Some(field) = lookup(mappings, path) else {
        return true;
    };
    mappings.type_name(path, field) == field.name()
        && matches!(
            field.main(),
            FieldType::Keyword
                | FieldType::Ip
                | FieldType::Boolean
                | FieldType::Long
                | FieldType::Integer
                | FieldType::Short
                | FieldType::Byte
                | FieldType::UnsignedLong
                | FieldType::Double
                | FieldType::Float
                | FieldType::HalfFloat
                | FieldType::ScaledFloat(_)
                | FieldType::Date(_)
                | FieldType::DateNanos(_)
                | FieldType::GeoPoint
        )
}
