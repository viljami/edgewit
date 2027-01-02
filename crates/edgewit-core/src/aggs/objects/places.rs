//! The place of an object among those of its document, which stays when the objects are read again. Samplers on objects
//! know them by it: they give the best ones to the aggregations inside once the shard has seen them all (ADR 0508).

use std::{collections::BTreeMap, sync::Arc};

use tantivy::{DocId, SegmentOrdinal};

use super::{Level, Step};
use crate::aggs::{
    nested::{is_apart, is_nested},
    reader::Reader,
    request::{Agg, AggKind},
    sample::Scored,
};

/// The places of some objects, by the document of a segment they are in, each in order.
#[derive(Debug, Default)]
pub struct Chosen(BTreeMap<DocId, Vec<usize>>);

impl Chosen {
    /// Adds the object at `place` among those of `doc`, the next in order.
    pub fn add(&mut self, doc: DocId, place: usize) {
        self.0.entry(doc).or_default().push(place);
    }

    /// Those in `docs`, where `inside` tells the objects of one.
    pub(super) fn of(&self, docs: &[DocId], inside: impl Fn(DocId) -> Vec<DocId>) -> Vec<DocId> {
        let chosen = docs.iter().filter_map(|doc| Some((*doc, self.0.get(doc)?)));
        let chosen = chosen.flat_map(|(doc, places)| {
            let all = inside(doc);
            let found = places.iter().filter_map(|place| all.get(*place).copied());
            found.collect::<Vec<_>>()
        });
        chosen.collect()
    }
}

/// Finds the documents of objects, one after the other.
pub struct Finder<'a> {
    level: &'a Level,
    /// The last document found, and its objects.
    last: Option<(DocId, Vec<DocId>)>,
}

impl<'a> Finder<'a> {
    #[must_use]
    pub fn new(level: &'a Level) -> Self {
        Self { level, last: None }
    }

    /// The document that `object` is in, and its place there.
    pub fn find(&mut self, object: DocId) -> Option<(DocId, usize)> {
        let known = self.last.as_ref();
        let known = known.and_then(|(doc, all)| Some((*doc, all.binary_search(&object).ok()?)));
        if known.is_some() {
            return known;
        }
        let doc = self.level.document(object)?;
        let all = self.level.objects(doc);
        let place = all.binary_search(&object).ok()?;
        self.last = Some((doc, all));
        Some((doc, place))
    }
}

impl Level {
    /// The segment of the documents.
    #[must_use]
    pub fn of_documents(&self) -> SegmentOrdinal {
        let inside = self.inside.as_ref();
        inside.map_or(self.ordinal, |inside| inside.outer.of_documents())
    }

    /// The document that `object` is in.
    fn document(&self, object: DocId) -> Option<DocId> {
        match &self.inside {
            None => Some(object),
            Some(inside) => inside.outer.document(*self.around(&[object]).first()?),
        }
    }

    /// The objects in the document `doc`, in order.
    fn objects(&self, doc: DocId) -> Vec<DocId> {
        match &self.inside {
            None => vec![doc],
            Some(inside) => self.inside(&inside.outer.objects(doc)),
        }
    }
}

/// Tells `readers`, those of `aggs` on `level`, what they run on: the objects of `level`, or documents without one. The
/// samplers on objects get the scores of the block's documents.
pub fn mark(
    aggs: &[Agg],
    readers: &mut [Reader],
    level: Option<&Arc<Level>>,
    scored: Option<&Arc<Scored>>,
) {
    for (agg, reader) in aggs.iter().zip(readers) {
        reader.level = level.cloned();
        if is_nested(&agg.kind) {
            let target = reader.steps.last().and_then(Step::target);
            let target = target.filter(|target| target.inside.is_some()).cloned();
            mark(&agg.subs, &mut reader.subs, target.as_ref(), scored);
        } else if matches!(agg.kind, AggKind::Sampler(_)) {
            reader.scored = scored.cloned();
        } else if !is_apart(&agg.kind) {
            mark(&agg.subs, &mut reader.subs, level, scored);
        }
    }
}
