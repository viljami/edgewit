//! The pipelines of documents that are written again: by `_update`, and by `_update_by_query` (ADR 0472). They run on the node
//! with the shard, once the whole document is known, and it stays where it is.

use edgewit_core::{
    bulk::{Action, Operation, Payload},
    catalog::IndexMeta,
    delete_by_query::{Found, Left, Pipelines},
    document::{self, Routed, Rules},
    engine::Engine,
    error::IndexError,
    if_match::IfMatch,
    search::Target,
};

use super::{
    Ingest, Stage,
    batch::{Batch, Done},
    named::Named,
};

/// A document that is written again.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Whole<'a> {
    /// The index or alias that the request names.
    pub index: &'a str,
    pub id: &'a str,
    pub routing: Option<&'a str>,
    pub source: &'a str,
}

/// Whether a document that is written again to `index` goes through pipelines: `requested`, or those of the index; its
/// `semantic` fields count as one.
pub(crate) fn runs_for(engine: &Engine, index: &str, requested: Option<&str>) -> bool {
    let own = Named::on(engine).by(index);
    let first = requested.or(own.default.as_deref());
    first.is_some_and(|id| id != "_none") || own.last.is_some() || own.semantic.is_some()
}

impl Ingest {
    /// What the pipelines leave of each of `documents`.
    pub(crate) fn again(
        &self,
        engine: &Engine,
        documents: &[Whole<'_>],
        requested: Option<&str>,
    ) -> Vec<Left> {
        // The shard is this node's, and whether a pipeline moves the document is looked at below.
        let ingest = Self {
            stage: Stage::Unrouted,
            ..self.clone()
        };
        let operations = documents.iter().map(|document| Operation {
            action: Action::Index,
            index: document.index.to_owned(),
            id: Some(document.id.to_owned()),
            payload: Payload::Source(document.source.to_owned()),
            pipeline: None,
            routing: document.routing.map(str::to_owned),
            if_match: IfMatch::default(),
        });
        let batch = ingest.operations(engine, operations.collect(), requested);
        let each = batch.each(documents.len()).into_iter().zip(documents);
        each.map(|(batch, document)| left(batch, *document))
            .collect()
    }
}

/// What became of `document` in `batch`, which is its own.
fn left(mut batch: Batch, document: Whole<'_>) -> Left {
    if !batch.split.is_empty() {
        return Err(IndexError::illegal_argument(
            "an ingest pipeline cannot split a document that is updated",
        ));
    }
    match (batch.done.pop(), batch.write.pop()) {
        (Some((_, Done::Failed(item))), _) => item.result.map(|_| None),
        (None, Some((_, operation))) => {
            let stays =
                operation.index == document.index && operation.id.as_deref() == Some(document.id);
            match operation.payload {
                Payload::Source(source) if stays => Ok(Some(source)),
                _ => Err(IndexError::illegal_argument(
                    "an ingest pipeline cannot change [_index] or [_id] of a document that is updated",
                )),
            }
        }
        _ => Ok(None),
    }
}

/// The pipelines of an `_update_by_query`.
pub(crate) struct ByQuery<'a> {
    pub ingest: &'a Ingest,
    pub engine: &'a Engine,
    /// Its `pipeline` parameter.
    pub requested: Option<&'a str>,
}

impl ByQuery<'_> {
    /// Maps the fields that `source`, which the pipelines left of `found`, adds to the index of `target`, and checks it.
    fn fit(&self, target: &mut Target, found: &Found, source: &str) -> Result<(), IndexError> {
        let fields = document::parse(source.as_bytes())?;
        let routing = found.routing.as_deref();
        let is_mapped = self
            .engine
            .map_dynamic(&target.0, &found.id, Routed::By(routing), &fields)?
            .is_some();
        if is_mapped {
            *target = self
                .engine
                .index_routed(&target.0.name, &found.id, routing)?;
        }
        let rules = Rules::of(&target.0).routed_by(routing);
        document::check(&rules, &found.id, &fields)
    }
}

impl Pipelines for ByQuery<'_> {
    fn run_for(&self, meta: &IndexMeta) -> bool {
        runs_for(self.engine, &meta.name, self.requested)
    }

    fn run(&self, target: &mut Target, found: &[Found]) -> Vec<Left> {
        let index = target.0.name.clone();
        let documents: Vec<Whole<'_>> = found
            .iter()
            .map(|found| Whole {
                index: &index,
                id: &found.id,
                routing: found.routing.as_deref(),
                source: &found.source,
            })
            .collect();
        let all = self.ingest.again(self.engine, &documents, self.requested);
        let all = all.into_iter().zip(found);
        all.map(|(left, found)| {
            if let Ok(Some(source)) = &left {
                self.fit(target, found, source)?;
            }
            left
        })
        .collect()
    }
}
