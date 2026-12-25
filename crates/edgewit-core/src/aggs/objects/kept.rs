//! `nested` aggregations on the columns of a segment, whose values are those of its objects one after the other (ADR
//! 0277). The aggregations inside are then opened once for the segment, and no document is read.

use std::{
    cell::Cell,
    sync::{Arc, atomic::Ordering},
};

use tantivy::SegmentReader;

use super::{Inside, Level, Objects, Source, Step, leads_to};
use crate::{
    aggs::{
        filter::{self, Matching},
        nested::is_nested,
        plan::Plan,
        reader::Reader,
        request::{Agg, AggKind},
    },
    fields::lookup,
    mapping::{FieldType, Mappings},
    search::{column, nested::aligned::objects::Asked},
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
        if let Some((objects, subs)) = shard.objects(agg, plan, path)? {
            reader.steps = vec![Step::Down(objects)];
            reader.subs = subs;
            reader.is_kept = true;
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

impl Shard<'_> {
    /// The objects at `path`, and the aggregations of `agg` opened on them; `None` when the columns cannot tell what
    /// these read.
    fn objects(
        &self,
        agg: &Agg,
        plan: &Plan,
        path: &str,
    ) -> tantivy::Result<Option<(Arc<Level>, Vec<Reader>)>> {
        let mappings = &self.source.meta.mappings;
        let levels = crate::search::nested::levels(mappings, "", path);
        if levels
            .iter()
            .any(|at| *at != path && leads_to(&plan.subs, at))
            || !can_read(&agg.subs, &plan.subs, mappings, path)
        {
            return Ok(None);
        }
        let Some(objects) = column::objects::Objects::of(self.segment, path)? else {
            return Ok(None);
        };
        let ordinal = self.source.last.fetch_sub(1, Ordering::Relaxed);
        let is_lost = Cell::new(false);
        let columns = |plan: &Plan| {
            let columns = plan.columns(self.segment)?;
            let columns = objects.columns(self.segment, &plan.path, columns)?;
            is_lost.set(is_lost.get() || columns.is_none());
            Ok(columns.unwrap_or_default())
        };
        let mut subs = Reader::open_on(&agg.subs, &plan.subs, &columns, ordinal)?;
        if is_lost.get() {
            return Ok(None);
        }
        let level = Arc::new(Level {
            path: path.to_owned(),
            segment: None,
            ordinal,
            inside: Some(Inside {
                objects: Objects::Kept(Arc::clone(&objects)),
                outer: Arc::clone(self.level),
            }),
        });
        let is_open = self.finish(&agg.subs, &plan.subs, &mut subs, &level, &objects)?;
        Ok(is_open.then_some((level, subs)))
    }

    /// Gives `readers`, those of `aggs` on the objects of `level`, their queries, and opens what leads back to the
    /// documents. False when the columns cannot answer a query.
    fn finish(
        &self,
        aggs: &[Agg],
        plans: &[Plan],
        readers: &mut [Reader],
        level: &Arc<Level>,
        objects: &column::objects::Objects,
    ) -> tantivy::Result<bool> {
        let documents = self.source.documents();
        let columns = |field: &str| {
            let columns = column::Columns::open(self.segment, field)?;
            objects.columns(self.segment, field, columns)
        };
        for ((agg, plan), reader) in aggs.iter().zip(plans).zip(readers) {
            if is_nested(&agg.kind) {
                if !self.reverse(agg, plan, reader, level)? {
                    return Ok(false);
                }
                continue;
            }
            for query in filter::queries(agg) {
                let Some(asked) = Asked::of(&documents, &level.path, query, columns)? else {
                    return Ok(false);
                };
                reader.matching.push(Matching::Objects(asked));
            }
            if !self.finish(&agg.subs, &plan.subs, &mut reader.subs, level, objects)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Opens the aggregations of `agg`, a `reverse_nested`, on the documents. False when a query has an error.
    fn reverse(
        &self,
        agg: &Agg,
        plan: &Plan,
        reader: &mut Reader,
        level: &Arc<Level>,
    ) -> tantivy::Result<bool> {
        let ordinal = self.level.ordinal;
        let mut subs = Reader::open(&agg.subs, &plan.subs, self.segment, ordinal, true)?;
        let Ok(weights) = filter::compile(&agg.subs, &self.source.documents()) else {
            return Ok(false);
        };
        filter::open(&agg.subs, &mut subs, &mut weights.iter(), self.segment)?;
        let (source, documents) = (self.source, self.level);
        open(
            &agg.subs,
            &plan.subs,
            &mut subs,
            source,
            documents,
            self.segment,
        )?;
        reader.steps = vec![Step::Up(Arc::clone(level))];
        reader.subs = subs;
        reader.is_kept = true;
        Ok(true)
    }
}

/// Whether `aggs`, on the objects at `path`, read nothing but the columns of fields of theirs, and lead nowhere but to
/// the documents.
fn can_read(aggs: &[Agg], plans: &[Plan], mappings: &Mappings, path: &str) -> bool {
    aggs.iter().zip(plans).all(|(agg, plan)| {
        let field = &*plan.path;
        let is_own = field.is_empty()
            || mappings.nested_scope(field) == Some(path) && has_values(mappings, field);
        let is_in = |plans| can_read(&agg.subs, plans, mappings, path);
        is_own
            && match &agg.kind {
                AggKind::ReverseNested(_) => plan.target.as_deref() == Some(""),
                AggKind::Nested(_)
                | AggKind::Joined(_)
                | AggKind::Sampler(_)
                | AggKind::Significant(_)
                | AggKind::TopHits(_)
                | AggKind::Global => false,
                _ => is_in(&plan.subs),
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
