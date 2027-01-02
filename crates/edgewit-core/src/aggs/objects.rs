//! Collecting `nested` and `reverse_nested` (ADR 0117). Before a block of documents is collected, [`prepare`] reads
//! their objects into an index in memory, on which the aggregations inside a `nested` are opened. [`collect`] then goes
//! from any of the block's documents to their objects, and from objects to what they are in.

use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

use serde_json::Value;
use tantivy::{
    DocAddress, DocId, Searcher, SegmentOrdinal, SegmentReader, TantivyDocument, schema::Value as _,
};

use super::{
    block, filter,
    nested::is_nested,
    plan::Plan,
    reader::Reader,
    request::{Agg, AggKind},
    state::State,
};
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    restrict,
    search::{
        column,
        compile::{Context, Place},
        knn::{Found, Near},
        nested::{self, Nesting, candidates, levels},
    },
    store::SchemaFields,
};

pub mod kept;
pub mod places;

pub use places::Chosen;

/// The shard whose documents hold the objects.
pub struct Source {
    meta: IndexMeta,
    searcher: Searcher,
    schema: SchemaFields,
    now: i64,
    shard: u32,
    /// The number of the last index in memory: each has its own, counted down from the top, so that none is taken for a
    /// segment of the shard or for one before it.
    last: AtomicU32,
    /// What the `knn` queries on objects found.
    near: Found,
}

impl Source {
    #[must_use]
    pub fn new(meta: &IndexMeta, ctx: &Context<'_>) -> Self {
        Self {
            meta: meta.clone(),
            searcher: ctx.searcher.clone(),
            schema: ctx.schema,
            now: ctx.now,
            shard: ctx.shard,
            last: AtomicU32::new(SegmentOrdinal::MAX),
            near: Found::default(),
        }
    }

    /// The `_source` of the document at `address`, as the user may see it.
    ///
    /// # Errors
    ///
    /// Any failure reading it.
    pub(super) fn written(&self, address: DocAddress) -> tantivy::Result<Value> {
        let doc: TantivyDocument = self.searcher.doc(address)?;
        let source = doc.get_first(self.schema.source);
        let source = source
            .and_then(|value| value.as_bytes())
            .unwrap_or_default();
        let source = restrict::source(&self.meta, source);
        serde_json::from_slice(&source).map_err(|err| std::io::Error::from(err).into())
    }

    /// For queries on the shard's documents.
    fn documents(&self) -> Context<'_> {
        let on = (&self.searcher, self.schema);
        Context {
            role: self.meta.role(),
            shard: self.shard,
            ..Place::of(&self.meta).context(&self.meta.mappings, on, self.now)
        }
    }

    /// For queries on `level`, given what finds the nearest documents of the shard.
    fn context<'a>(&'a self, level: &'a Level, near: &'a Near<'a>) -> Context<'a> {
        let documents = self.documents();
        match level.inside.as_ref().map(|inside| &inside.objects) {
            Some(Objects::Read {
                objects, searcher, ..
            }) => Context {
                searcher,
                nesting: Nesting::on(objects, near, level.depth()),
                ..documents
            },
            _ => documents,
        }
    }

    fn near(&self) -> Near<'_> {
        Near::new(&self.documents(), self.near.clone())
    }
}

/// Documents aggregations run on: a segment of the shard, or the objects of a block of its documents.
pub struct Level {
    /// The `nested` field of the objects, empty for documents.
    path: String,
    /// None when there is no object.
    segment: Option<SegmentReader>,
    ordinal: SegmentOrdinal,
    /// What only objects have.
    inside: Option<Inside>,
}

struct Inside {
    objects: Objects,
    outer: Arc<Level>,
}

/// The objects of a level.
enum Objects {
    /// Those of a block of documents.
    Read {
        objects: nested::objects::Objects,
        /// The index of the objects.
        searcher: Searcher,
        /// The document of `outer` each object is in, in order.
        parents: Vec<DocId>,
    },
    /// Those of a segment, whose columns have what is read of them, by the documents or objects of `outer` they are in.
    Kept(Arc<column::objects::Objects>),
}

impl Level {
    /// How many `nested` aggregations it is in.
    fn depth(&self) -> usize {
        let inside = self.inside.as_ref();
        inside.map_or(0, |inside| 1 + inside.outer.depth())
    }

    /// The documents of a segment.
    #[must_use]
    pub fn root(segment: &SegmentReader, ordinal: SegmentOrdinal) -> Self {
        Self {
            path: String::new(),
            segment: Some(segment.clone()),
            ordinal,
            inside: None,
        }
    }

    /// The objects at `path` of `docs`, documents of `outer`, with the values of `fields`.
    fn read(
        source: &Source,
        outer: &Arc<Self>,
        path: &str,
        fields: Option<Vec<&str>>,
        docs: &[DocId],
    ) -> Result<Self, IndexError> {
        let segment = if outer.inside.is_some() {
            0
        } else {
            outer.ordinal
        };
        let docs: Vec<DocAddress> = docs
            .iter()
            .map(|doc| DocAddress::new(segment, *doc))
            .collect();
        let near = source.near();
        let ctx = source.context(outer, &near);
        let (searcher, objects) = nested::objects::of(&ctx, path, fields, &docs)?;
        Ok(Self {
            path: path.to_owned(),
            segment: searcher.segment_readers().first().cloned(),
            ordinal: source.last.fetch_sub(1, Ordering::Relaxed),
            inside: Some(Inside {
                objects: Objects::Read {
                    parents: objects.parents().collect(),
                    objects,
                    searcher,
                },
                outer: Arc::clone(outer),
            }),
        })
    }

    /// Every object of the block.
    fn all(&self) -> Vec<DocId> {
        match self.inside.as_ref().map(|inside| &inside.objects) {
            Some(Objects::Read { parents, .. }) => (0..).take(parents.len()).collect(),
            _ => Vec::new(),
        }
    }

    /// The objects in `docs`, documents in order.
    fn inside(&self, docs: &[DocId]) -> Vec<DocId> {
        let mut out = Vec::new();
        match self.inside.as_ref().map(|inside| &inside.objects) {
            None => {}
            Some(Objects::Kept(objects)) => {
                out.extend(docs.iter().flat_map(|doc| objects.inside(*doc)));
            }
            Some(Objects::Read { parents, .. }) => {
                for doc in docs {
                    let start = parents.partition_point(|parent| parent < doc);
                    let inside = parents[start..].iter().take_while(|parent| *parent == doc);
                    out.extend((0..).skip(start).zip(inside).map(|(object, _)| object));
                }
            }
        }
        out
    }

    /// What `docs`, objects in order, are in: in order too, each once.
    fn around(&self, docs: &[DocId]) -> Vec<DocId> {
        match self.inside.as_ref().map(|inside| &inside.objects) {
            None => Vec::new(),
            Some(Objects::Kept(objects)) => objects.around(docs),
            Some(Objects::Read { parents, .. }) => {
                let mut out: Vec<DocId> = docs.iter().map(|doc| parents[*doc as usize]).collect();
                out.dedup();
                out
            }
        }
    }
}

/// One step from documents to others.
pub enum Step {
    /// To the objects at this level that are in them.
    Down(Arc<Level>),
    /// From objects at this level to what they are in.
    Up(Arc<Level>),
}

impl Step {
    /// Where `docs`, in order, lead: in order too, each once.
    fn take(&self, docs: &[DocId]) -> Vec<DocId> {
        match self {
            Self::Down(level) => level.inside(docs),
            Self::Up(level) => level.around(docs),
        }
    }

    /// Where it leads, when it is between documents and objects.
    fn target(&self) -> Option<&Arc<Level>> {
        match self {
            Self::Down(level) => Some(level),
            Self::Up(level) => level.inside.as_ref().map(|inside| &inside.outer),
        }
    }
}

impl Reader {
    /// Where its steps lead from `docs`, in order: in order too, each once.
    fn lead(&self, docs: &[DocId]) -> Vec<DocId> {
        let docs = docs.to_vec();
        self.steps.iter().fold(docs, |docs, step| step.take(&docs))
    }
}

/// Reads the objects of `docs`, documents of `level`, that `aggs` need, and opens the aggregations on them.
///
/// # Errors
///
/// The memory limit's, and any tantivy failure.
pub fn prepare(
    aggs: &[Agg],
    plans: &[Plan],
    readers: &mut [Reader],
    source: &Source,
    level: &Arc<Level>,
    docs: &[DocId],
) -> Result<(), IndexError> {
    for ((agg, plan), reader) in aggs.iter().zip(plans).zip(readers) {
        if !is_nested(&agg.kind) {
            // A sampler has no readers for those inside.
            prepare(&agg.subs, &plan.subs, &mut reader.subs, source, level, docs)?;
            continue;
        }
        let Some(target) = &plan.target else {
            continue;
        };
        if reader.is_kept {
            if let Some(at) = reader.steps.last().and_then(Step::target).map(Arc::clone) {
                let docs = reader.lead(docs);
                filter::mark(&agg.subs, &mut reader.subs, &docs);
                prepare(&agg.subs, &plan.subs, &mut reader.subs, source, &at, &docs)?;
            }
            continue;
        }
        let mut at = Arc::clone(level);
        let mut docs = docs.to_vec();
        if let AggKind::Nested(_) = agg.kind {
            for path in levels(&source.meta.mappings, &level.path, target) {
                if path != target && !leads_to(&plan.subs, path) {
                    continue;
                }
                let fields = read_by(&agg.subs, &plan.subs);
                at = Arc::new(Level::read(source, &at, path, fields, &docs)?);
                docs = at.all();
                reader.steps.push(Step::Down(Arc::clone(&at)));
            }
        } else {
            while at.path != *target {
                let Some(inside) = &at.inside else {
                    break;
                };
                let step = Step::Up(Arc::clone(&at));
                docs = step.take(&docs);
                reader.steps.push(step);
                at = Arc::clone(&inside.outer);
            }
            if at.inside.is_some() {
                // What is read from there has the same place among the objects of its document on every way.
                docs = at.all();
            }
        }
        if let Some(segment) = &at.segment {
            let lasting = at.inside.is_none();
            reader.subs = Reader::open(&agg.subs, &plan.subs, segment, at.ordinal, lasting)
                .map_err(std::io::Error::other)?;
            let near = source.near();
            let weights = filter::compile(&agg.subs, &source.context(&at, &near))?;
            filter::open(&agg.subs, &mut reader.subs, &mut weights.iter(), segment)
                .map_err(std::io::Error::other)?;
            filter::mark(&agg.subs, &mut reader.subs, &docs);
            prepare(&agg.subs, &plan.subs, &mut reader.subs, source, &at, &docs)?;
        }
    }
    Ok(())
}

/// Lets go of the objects [`prepare`] read.
pub fn forget(readers: &mut [Reader]) {
    for reader in readers {
        if reader.steps.is_empty() || reader.is_kept {
            forget(&mut reader.subs);
        } else {
            reader.subs.clear();
            reader.steps.clear();
        }
    }
}

/// Whether an aggregation of `plans`, at any depth, leads to the objects at `path`.
fn leads_to(plans: &[Plan], path: &str) -> bool {
    plans
        .iter()
        .any(|plan| plan.target.as_deref() == Some(path) || leads_to(&plan.subs, path))
}

/// The fields that `aggs` read, at any depth, or `None` when a query of theirs may read any.
fn read_by<'a>(aggs: &'a [Agg], plans: &'a [Plan]) -> Option<Vec<&'a str>> {
    let mut fields = Vec::new();
    for (agg, plan) in aggs.iter().zip(plans) {
        if !plan.path.is_empty() {
            fields.push(plan.path.as_str());
        }
        for query in filter::queries(agg) {
            fields.extend(candidates::reads(query)?);
        }
        fields.extend(read_by(&agg.subs, &plan.subs)?);
    }
    Some(fields)
}

/// Adds `docs` to the bucket of a `nested` or `reverse_nested`; false for another aggregation.
pub fn collect(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    state: &mut State,
    docs: &[DocId],
) -> bool {
    let State::Ranges(buckets) = state else {
        return false;
    };
    if !is_nested(&agg.kind) {
        return false;
    }
    if let (Some(bucket), Some(_)) = (buckets.first_mut(), &plan.target) {
        let docs = match &reader.chosen {
            Some(chosen) => chosen.of(docs, |doc| reader.lead(&[doc])),
            None => reader.lead(docs),
        };
        bucket.count += u64::try_from(docs.len()).unwrap_or(u64::MAX);
        if !docs.is_empty() {
            block::collect(
                &agg.subs,
                &plan.subs,
                &mut reader.subs,
                &mut bucket.subs,
                &docs,
            );
        }
    }
    true
}

#[cfg(test)]
mod tests;
