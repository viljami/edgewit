//! From documents to their objects, and on to those in them that match (ADR 0281).

use std::sync::Arc;

use tantivy::{DocAddress, DocId, SegmentReader};

use super::{Places, plan, segment::places_in, told_objects};
use crate::{
    error::IndexError,
    search::{
        column::objects::Objects,
        compile::Context,
        nested::{MOST_OBJECTS, Nested, is_under, levels},
    },
};

/// Which objects of the last of `steps` match in each of `parents`, documents in order. Each of the others has matches that
/// the objects of the next one must be in. `None` when columns cannot tell.
///
/// # Errors
///
/// Any failure to read a column.
pub fn down(
    ctx: &Context<'_>,
    steps: &[Nested],
    parents: &[DocAddress],
) -> Result<Option<Places>, IndexError> {
    if !steps.is_sorted_by(|outer, inner| is_under(&inner.path, &outer.path)) {
        return Ok(None);
    }
    let plans = steps.iter().map(|step| plan(ctx, step, false));
    let Some(plans) = plans.collect::<Option<Vec<_>>>() else {
        return Ok(None);
    };
    let mut plans = steps.iter().zip(plans);
    let Some((mut outer, first)) = plans.next() else {
        return Ok(None);
    };
    let (mut found, mut unread) = first.places(ctx, outer, parents)?;
    for (step, plan) in plans {
        let docs: Vec<DocAddress> = found.iter().map(|(at, _)| *at).collect();
        let (inside, left) = plan.places(ctx, step, &docs)?;
        unread.extend(left);
        let around = std::mem::take(&mut found);
        let mut around = around.into_iter();
        for docs in inside.chunk_by(|a, b| a.0.segment_ord == b.0.segment_ord) {
            let reader = ctx.searcher.segment_reader(docs[0].0.segment_ord);
            let link = Link::open(ctx, (&outer.path, &step.path), reader);
            let link = link.map_err(std::io::Error::other)?;
            for &(at, met) in docs {
                let Some(link) = &link else {
                    unread.push(at);
                    continue;
                };
                let of_doc = around.find(|(doc, _)| *doc == at);
                let met = of_doc.map_or(0, |(_, around)| met & link.inside(at.doc_id, around));
                if met != 0 {
                    found.push((at, met));
                }
            }
        }
        outer = step;
    }
    unread.sort_unstable();
    Ok(Some((found, unread)))
}

/// The objects of two `nested` fields in a segment, one in the other.
struct Link {
    outer: Arc<Objects>,
    inner: Arc<Objects>,
    between: Arc<Objects>,
}

impl Link {
    fn open(
        ctx: &Context<'_>,
        (outer, inner): (&str, &str),
        reader: &SegmentReader,
    ) -> tantivy::Result<Option<Self>> {
        let mut path = vec![outer];
        path.extend(levels(ctx.mappings, outer, inner));
        let around = told_objects(ctx, outer, reader)?;
        let (Some(outer), Some(inner), Some(between)) = (
            around,
            told_objects(ctx, inner, reader)?,
            Objects::between(reader, &path)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(Self {
            outer,
            inner,
            between,
        }))
    }

    /// Which of the inner objects of `doc` are in those of `around`, a bit for each.
    fn inside(&self, doc: DocId, around: u64) -> u64 {
        let first = self.inner.inside(doc).start;
        let objects = self.outer.inside(doc).zip(0..u64::BITS);
        let objects = objects.filter(|(_, place)| around >> place & 1 == 1);
        let places = objects.flat_map(|(object, _)| places_in(&self.between, object, first));
        let places = places.filter(|place| *place < MOST_OBJECTS);
        places.fold(0, |all, place| all | 1 << place)
    }
}
