//! Running pipelines on writes (ADR 0042): an `index` or `create` runs the pipeline it names (the `pipeline`
//! parameter, or the bulk action's), else the index's `index.default_pipeline`, and then its
//! `index.final_pipeline`, as OpenSearch's `IngestService` resolves them. `_none` names no pipeline. Date math in an
//! `_index` the first pipeline sets is resolved before the final pipeline is looked up (ADR 0043).

use std::{sync::Arc, time::Instant};

use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    ingest::{
        Pipeline,
        document::Document,
        processor::{Env, Flow},
    },
    settings::IndexSettings,
};
use serde_json::Value;

use super::{
    Ingest, Stage,
    batch::{Batch, Done},
};
use crate::security::bodies;

/// What a write does after its pipelines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prepared {
    /// Writes `source` to `index` as `id`, generated when `None`.
    Write(Ingested),
    /// Writes each of the documents a pipeline split this one into, of which there is at least one (ADR 0184).
    Split(Vec<Ingested>),
    /// A pipeline dropped the document, or every part of it: nothing is written.
    Dropped { index: String, id: Option<String> },
}

/// A document as its pipelines left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ingested {
    pub index: String,
    pub id: Option<String>,
    pub routing: Option<String>,
    pub source: String,
}

/// How many bytes the documents of one request may be split into: as many as four documents may. A node with little memory,
/// or many writes, has less room (`indexing_pressure.memory.limit`).
pub const ROOM: usize = 256 << 20;

/// One `index` or `create` before its pipelines.
#[derive(Debug, Clone, Copy)]
pub struct Write<'a> {
    pub index: &'a str,
    pub id: Option<&'a str>,
    /// The custom routing the request gives (ADR 0097).
    pub routing: Option<&'a str>,
    pub source: &'a str,
    /// The pipeline the request names, if any.
    pub pipeline: Option<&'a str>,
}

impl Ingest {
    /// Runs the pipelines of `write`; also whether any ran. A split takes its bytes from `room`.
    ///
    /// # Errors
    ///
    /// A missing pipeline, a source that is not an object, a processor's failure, an empty id, a final pipeline that changes the
    /// index, or an index that the caller may not write to.
    pub fn prepare(
        &self,
        engine: &Engine,
        write: Write<'_>,
        room: &mut usize,
    ) -> Result<(Prepared, bool), IndexError> {
        if self.stage == Stage::Done {
            return Ok((unchanged(write), false));
        }
        let settings = settings_for(engine, write.index);
        let first = match write.pipeline {
            Some(named) => Some(named.to_owned()),
            None => settings
                .as_ref()
                .and_then(|settings| settings.default_pipeline.clone()),
        }
        .filter(|id| id != "_none");
        let last = final_pipeline(settings.as_ref());
        if first.is_none() && last.is_none() {
            return Ok((unchanged(write), false));
        }
        let lookup = |id: &str| self.pipelines.pipeline(id).ok().flatten();
        let mut env = Env::new(&lookup);
        let free = self.held.as_ref().map_or(usize::MAX, |held| held.free());
        env.room.bytes = env.room.bytes.min(*room).min(free);
        let before = env.room.bytes;
        let mut docs = Docs::Whole(document(write)?);
        if let Some(id) = &first {
            docs = docs.each(|doc| run(&lookup, id, doc, &mut env))?;
        }
        docs = docs.each(|doc| {
            resolve_date_math(doc)?;
            // A pipeline that moved the document to another index runs that index's final pipeline instead.
            let index = current_index(doc);
            let moved = (index != write.index).then(|| settings_for(engine, &index));
            let last = moved.map_or_else(|| last.clone(), |moved| final_pipeline(moved.as_ref()));
            let Some(id) = &last else {
                return Ok(Flow::Continue);
            };
            let mut flow = run(&lookup, id, doc, &mut env)?;
            let whole = (flow == Flow::Continue).then_some(&*doc);
            if whole
                .into_iter()
                .chain(&*flow.parts())
                .any(|doc| current_index(doc) != index)
            {
                return Err(IndexError::of(
                    ErrorKind::IllegalStateException,
                    format!("FINAL pipeline [{id}] can't change the target index"),
                ));
            }
            Ok(flow)
        })?;
        let taken = before - env.room.bytes;
        *room -= taken;
        if let Some(held) = &self.held {
            held.add(u64::try_from(taken).unwrap_or(u64::MAX))?;
        }
        let prepared = match docs {
            Docs::Whole(doc) => Prepared::Write(self.ingested(engine, write, doc)?),
            Docs::Split(docs) if !docs.is_empty() => {
                let docs = docs.into_iter();
                let docs = docs.map(|doc| self.ingested(engine, write, doc));
                Prepared::Split(docs.collect::<Result<_, _>>()?)
            }
            Docs::Split(_) => Prepared::Dropped {
                index: write.index.to_owned(),
                id: write.id.map(str::to_owned),
            },
            Docs::Dropped(mut doc) => dropped(&mut doc, write),
        };
        Ok((prepared, true))
    }

    /// What `write` writes for `doc`, one that its pipelines left.
    fn ingested(
        &self,
        engine: &Engine,
        write: Write<'_>,
        mut doc: Document,
    ) -> Result<Ingested, IndexError> {
        let index = doc
            .take_metadata("_index")
            .unwrap_or_else(|| write.index.to_owned());
        let id = doc.take_metadata("_id");
        if id.as_deref() == Some("") {
            return Err(IndexError::illegal_argument(
                "if _id is specified it must not be empty",
            ));
        }
        let routing = doc
            .take_metadata("_routing")
            .filter(|routing| !routing.is_empty());
        // This node holds the shard of the request's routing, which therefore stays (ADR 0097).
        let routed = self.stage == Stage::Shard;
        let routing = if routed {
            write.routing.map(str::to_owned)
        } else {
            routing
        };
        // A part of a document has an id of its own.
        if routed && (index != write.index || id.as_deref() != write.id) {
            return Err(IndexError::illegal_argument(
                "an ingest pipeline that changes [_index] or [_id] needs every node of the cluster to run Edgewit 7.13 or later",
            ));
        }
        if index != write.index
            && let Some(caller) = &self.caller
        {
            bodies::allow_write(engine.catalog(), caller, &index)?;
        }
        Ok(Ingested {
            index,
            id,
            routing,
            source: Value::Object(doc.into_ctx()).to_string(),
        })
    }

    /// Runs [`Ingest::prepare`] on each `index` and `create` of `operations`. Returns the operations to write, and
    /// the items of those that failed or were dropped, by position; the time the pipelines took when any ran.
    #[must_use]
    pub fn operations(
        &self,
        engine: &Engine,
        operations: Vec<edgewit_core::bulk::Operation>,
        requested: Option<&str>,
    ) -> Batch {
        self.operations_in(engine, operations, requested, &mut ROOM.clone())
    }

    /// As [`Ingest::operations`], for a part of a request whose documents may still be split into `room` bytes.
    pub(crate) fn operations_in(
        &self,
        engine: &Engine,
        operations: Vec<edgewit_core::bulk::Operation>,
        requested: Option<&str>,
        room: &mut usize,
    ) -> Batch {
        use edgewit_core::bulk::{Action, Payload};
        let started = Instant::now();
        let mut batch = Batch::default();
        let mut ran = false;
        for (position, mut operation) in operations.into_iter().enumerate() {
            let source = match &mut operation.payload {
                Payload::Source(source)
                    if matches!(operation.action, Action::Index | Action::Create) =>
                {
                    std::mem::take(source)
                }
                _ => {
                    batch.write.push(((position, 0), operation));
                    continue;
                }
            };
            let write = Write {
                index: &operation.index,
                id: operation.id.as_deref(),
                routing: operation.routing.as_deref(),
                source: &source,
                pipeline: operation.pipeline.as_deref().or(requested),
            };
            match self.prepare(engine, write, room) {
                Ok((prepared, any)) => {
                    ran |= any;
                    batch.add(position, operation, prepared);
                }
                Err(error) => {
                    ran = true;
                    batch
                        .done
                        .push(((position, 0), Done::failed(operation, error)));
                }
            }
        }
        batch.took = ran.then(|| started.elapsed());
        batch
    }
}

/// Runs the stored pipeline `id` on `doc`.
fn run(
    lookup: &dyn Fn(&str) -> Option<Arc<Pipeline>>,
    id: &str,
    doc: &mut Document,
    env: &mut Env<'_>,
) -> Result<Flow, IndexError> {
    let pipeline = lookup(id).ok_or_else(|| {
        IndexError::illegal_argument(format!("pipeline with id [{id}] does not exist"))
    })?;
    pipeline.run(id, doc, env)
}

fn unchanged(write: Write<'_>) -> Prepared {
    Prepared::Write(Ingested {
        index: write.index.to_owned(),
        id: write.id.map(str::to_owned),
        routing: write.routing.map(str::to_owned),
        source: write.source.to_owned(),
    })
}

/// The document `write` gives its pipelines.
fn document(write: Write<'_>) -> Result<Document, IndexError> {
    let Ok(Value::Object(source)) = serde_json::from_str::<Value>(write.source) else {
        return Err(IndexError::parse(
            "the document source must be a JSON object to run an ingest pipeline",
        ));
    };
    Ok(Document::new(
        source,
        &[
            ("_index", Some(write.index.to_owned())),
            ("_id", write.id.map(str::to_owned)),
            ("_routing", write.routing.map(str::to_owned)),
        ],
        edgewit_core::ingest::timestamp(),
    ))
}

/// The documents that a write has between its pipelines.
enum Docs {
    Whole(Document),
    Split(Vec<Document>),
    Dropped(Document),
}

impl Docs {
    /// Runs `step` on each of them.
    fn each(
        self,
        mut step: impl FnMut(&mut Document) -> Result<Flow, IndexError>,
    ) -> Result<Self, IndexError> {
        Ok(match self {
            Self::Whole(mut doc) => match step(&mut doc)? {
                Flow::Continue => Self::Whole(doc),
                Flow::Drop => Self::Dropped(doc),
                Flow::Split(parts) => Self::Split(parts),
            },
            Self::Split(docs) => {
                let mut parts = Vec::with_capacity(docs.len());
                for mut doc in docs {
                    match step(&mut doc)? {
                        Flow::Continue => parts.push(doc),
                        Flow::Drop => {}
                        Flow::Split(more) => parts.extend(more),
                    }
                }
                Self::Split(parts)
            }
            Self::Dropped(doc) => Self::Dropped(doc),
        })
    }
}

fn dropped(doc: &mut Document, write: Write<'_>) -> Prepared {
    Prepared::Dropped {
        index: doc
            .take_metadata("_index")
            .unwrap_or_else(|| write.index.to_owned()),
        id: doc.take_metadata("_id"),
    }
}

fn current_index(doc: &Document) -> String {
    doc.ctx()
        .get("_index")
        .map(edgewit_core::ingest::java::to_string)
        .unwrap_or_default()
}

/// Resolves an `_index` like `<logs-{now/d}>` that a pipeline set (the `date_index_name` processor's), as OpenSearch
/// resolves date math in index names.
fn resolve_date_math(doc: &mut Document) -> Result<(), IndexError> {
    let index = current_index(doc);
    if !index.starts_with('<') {
        return Ok(());
    }
    let now = i64::try_from(crate::nodes_stats::system::now_millis()).unwrap_or(i64::MAX);
    let resolved = edgewit_core::ingest::index_name::resolve(&index, now)?;
    doc.ctx_mut()
        .insert("_index".to_owned(), Value::String(resolved));
    Ok(())
}

fn final_pipeline(settings: Option<&IndexSettings>) -> Option<String> {
    settings
        .and_then(|settings| settings.final_pipeline.clone())
        .filter(|id| id != "_none")
}

/// The settings of index `name` (an index or an alias), or those a new index of that name would get from its
/// templates.
fn settings_for(engine: &Engine, name: &str) -> Option<IndexSettings> {
    match engine.index(name) {
        Ok(meta) => Some(meta.settings),
        Err(_) => engine
            .new_for_write(name, b"{}")
            .ok()
            .map(|meta| meta.settings),
    }
}

#[cfg(test)]
mod tests;
