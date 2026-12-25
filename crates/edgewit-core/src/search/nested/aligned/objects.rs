//! A query on the objects of a `nested` field, answered from what a segment tells of them.

use tantivy::{DocId, SegmentReader};

use super::{
    Plan, on_objects,
    plain::plain,
    segment::{Resolved, Segment},
};
use crate::search::{
    bm25::object_counts,
    column::objects::Objects,
    compile::Context,
    nested::{MOST_OBJECTS, Nested, ScoreMode},
    query::Query,
};

/// The query on the objects of a segment.
pub struct Asked {
    segment: Segment,
    /// The last document asked for, and which of its objects match, when it takes a document to tell: a text has the words
    /// of all its objects, and a `nested` query finds what is in them.
    last: Option<(DocId, u64)>,
    by_document: bool,
}

impl Asked {
    /// That of `query` on the objects at `path`; `None` when `reader` does not tell what it asks, or when it has an error.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn of(
        ctx: &Context<'_>,
        path: &str,
        query: &Query,
        reader: &SegmentReader,
    ) -> tantivy::Result<Option<Self>> {
        let Some(query) = plain(ctx, query) else {
            return Ok(None);
        };
        let nested = Nested {
            path: path.to_owned(),
            query: Box::new(query),
            score_mode: ScoreMode::None,
            ignore_unmapped: false,
            inner_hits: None,
            boost: 1.0,
        };
        let Some(plan) = on_objects(ctx, &nested, false, false) else {
            return Ok(None);
        };
        let by_document = !plan.texts.is_empty() || !plan.inside.is_empty();
        let segment = Segment::opened(&plan, ctx, path, reader)?;
        let is_told = |segment: &Segment| {
            segment.objects.is_some() && (!by_document || tells_all(ctx, &plan, segment))
        };
        Ok(segment.filter(is_told).map(|segment| Self {
            segment,
            last: None,
            by_document,
        }))
    }

    /// Whether the query matches `object`, which comes after those asked before.
    pub fn has(&mut self, object: DocId) -> bool {
        let Some(objects) = self.segment.objects.as_deref() else {
            return false;
        };
        if !self.by_document {
            return self.is_met(&self.segment.checks[0], object);
        }
        let known = self
            .last
            .filter(|(doc, _)| objects.inside(*doc).contains(&object));
        let (doc, met) = known.unwrap_or_else(|| {
            let doc = objects.document(object);
            (doc, self.met(objects, doc))
        });
        self.last = Some((doc, met));
        let mut places = objects.inside(doc).zip(0..u64::BITS);
        places.any(|(at, place)| at == object && met >> place & 1 == 1)
    }

    /// Which objects of `doc` match, a bit for each.
    fn met(&self, objects: &Objects, doc: DocId) -> u64 {
        if !self.segment.go(doc) {
            return 0;
        }
        let every = objects.inside(doc).zip(0..u64::BITS);
        let every = every.fold(0, |every, (_, place)| every | 1 << place);
        self.segment.met(&self.segment.checks[0], doc, every) & every
    }

    fn is_met(&self, check: &Resolved, object: DocId) -> bool {
        match check {
            Resolved::Every => true,
            Resolved::Value(field, tests) => tests.any(&self.segment.columns[*field], object),
            // No query with one gets here.
            Resolved::Text(_) | Resolved::Inside(_) => false,
            Resolved::All(checks) => checks.iter().all(|check| self.is_met(check, object)),
            Resolved::Any(checks) => checks.iter().any(|check| self.is_met(check, object)),
            Resolved::Least(least, checks) => {
                let met = checks.iter().filter(|check| self.is_met(check, object));
                met.count() >= *least
            }
            Resolved::Not(check) => !self.is_met(check, object),
        }
    }
}

/// Whether every document of `segment` tells what `plan` asks of its objects: none has more than there are bits, and all
/// tell their texts apart.
fn tells_all(ctx: &Context<'_>, plan: &Plan, segment: &Segment) -> bool {
    let objects = segment.objects.as_ref();
    let mut inside = plan.inside.iter().zip(&segment.inside);
    objects.is_some_and(|objects| objects.most() <= MOST_OBJECTS)
        && plan
            .texts
            .fields()
            .all(|field| object_counts::with_text(ctx.searcher, field).is_some())
        && inside.all(|(inside, (_, segment))| tells_all(ctx, &inside.plan, segment))
}
