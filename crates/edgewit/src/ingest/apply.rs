//! Running pipelines on writes (ADR 0042): an `index` or `create` runs the pipeline it names (the `pipeline`
//! parameter, or the bulk action's), else the index's `index.default_pipeline`, and then its
//! `index.final_pipeline`, as OpenSearch's `IngestService` resolves them. `_none` names no pipeline. Date math in an
//! `_index` the first pipeline sets is resolved before the final pipeline is looked up (ADR 0043).

use std::{sync::Arc, time::Instant};

use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
    ingest::{
        Pipeline,
        counts::{Ended, Operation},
        document::{Document, VERSIONS},
        models::Models,
        processor::{Env, Flow},
        timestamp,
    },
    settings::IndexSettings,
};
use edgewit_neural_stats::usage::Usage;
use serde_json::Value;

use super::{Ingest, Stage, models::Indices, named::Named};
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

/// What ran for a write, to be counted.
#[derive(Default)]
struct Kept {
    used: Vec<Usage>,
    ended: Vec<Ended>,
}

/// What the pipelines of a write leave, and whether any ran.
pub(super) type Ran = (Prepared, bool);

/// How often a document may wait for models: a pipeline that asks more models one after the other than this is refused.
pub(super) const ROUNDS: usize = 100;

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
    ) -> Result<Ran, IndexError> {
        let named = Named::on(engine);
        let mut models = Models::default();
        let mut at = None;
        for _ in 0..ROUNDS {
            if let Some(ran) = self.attempt(&named, write, room, (&mut models, &mut at)) {
                return ran;
            }
            self.models.ask(&mut models, self.caller.as_deref());
        }
        Err(too_many_rounds())
    }

    /// [`Ingest::prepare`] with what `models` say; `None` when it asks more of them, and is to run again. `at` keeps when
    /// the document came.
    pub(super) fn attempt(
        &self,
        named: &Named<'_>,
        write: Write<'_>,
        room: &mut usize,
        (models, at): (&mut Models, &mut Option<String>),
    ) -> Option<Result<Ran, IndexError>> {
        if self.stage == Stage::Done {
            return Some(Ok((unchanged(write), false)));
        }
        let mut kept = Kept::default();
        let ran = self.run(named, write, *room, (models, at, &mut kept));
        if models.take_wait() {
            // What ran runs again.
            return None;
        }
        self.models.count(&kept.used);
        kept.ended.into_iter().for_each(Ended::count);
        Some(ran.and_then(|(prepared, taken)| {
            let Some(taken) = taken else {
                return Ok((prepared, false));
            };
            *room -= taken;
            if let Some(held) = &self.held {
                held.add(u64::try_from(taken).unwrap_or(u64::MAX))?;
            }
            Ok((prepared, true))
        }))
    }

    /// What the pipelines of `write` leave, and the bytes that it was split into when any ran.
    fn run(
        &self,
        named: &Named<'_>,
        write: Write<'_>,
        room: usize,
        (models, at, kept): (&mut Models, &mut Option<String>, &mut Kept),
    ) -> Result<(Prepared, Option<usize>), IndexError> {
        let engine = named.engine;
        let own = named.by(write.index);
        let first = write.pipeline.or(own.default.as_deref());
        let first = first.filter(|id| *id != "_none");
        let last = &own.last;
        if first.is_none() && last.is_none() && own.semantic.is_none() {
            return Ok((unchanged(write), None));
        }
        let lookup = |id: &str| self.pipelines.pipeline(id).ok().flatten();
        let mut env = Env::new(&lookup);
        let free = self.held.as_ref().map_or(usize::MAX, |held| held.free());
        env.room.bytes = env.room.bytes.min(room).min(free);
        env.models = Some(models);
        env.used = Some(&mut kept.used);
        env.ended = Some(&mut kept.ended);
        let stored = (&lookup as Lookup<'_>, self.pipelines.total());
        let indices = Indices(engine);
        env.target = Some(&indices);
        let before = env.room.bytes;
        let mut docs = Docs::Whole(document(write, at.get_or_insert_with(timestamp))?);
        if let Some(id) = first {
            docs = docs.each(|doc| run(stored, id, doc, &mut env))?;
        }
        docs = docs.each(|doc| {
            resolve_date_math(doc)?;
            // A pipeline that moved the document to another index runs that index's final pipeline instead.
            let index = current_index(doc);
            let moved = (index != write.index).then(|| named.by(&index));
            let last = moved.as_ref().map_or(last, |moved| &moved.last);
            let Some(id) = last else {
                return Ok(Flow::Continue);
            };
            let mut flow = run(stored, id, doc, &mut env)?;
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
        if self.models.embeds() {
            docs = docs.each(|doc| {
                let index = current_index(doc);
                let moved = (index != write.index).then(|| named.by(&index));
                let own = moved.as_ref().unwrap_or(&own);
                if let Some(semantic) = &own.semantic {
                    semantic.run(doc, &mut env)?;
                }
                Ok(Flow::Continue)
            })?;
        }
        let taken = before - env.room.bytes;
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
        Ok((prepared, Some(taken)))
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
        if let Some(name) = VERSIONS.iter().find(|name| doc.ctx().contains_key(**name)) {
            return Err(IndexError::illegal_argument(format!(
                "an ingest pipeline of Edgewit cannot set [{name}]"
            )));
        }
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
}

pub(super) fn too_many_rounds() -> IndexError {
    IndexError::illegal_argument(format!(
        "an ingest pipeline cannot ask models more than {ROUNDS} times one after the other"
    ))
}

/// Finds a stored pipeline.
type Lookup<'a> = &'a dyn Fn(&str) -> Option<Arc<Pipeline>>;

/// Runs the stored pipeline `id` on `doc`, counted in `total` too.
fn run(
    (lookup, total): (Lookup<'_>, &Arc<Operation>),
    id: &str,
    doc: &mut Document,
    env: &mut Env<'_>,
) -> Result<Flow, IndexError> {
    let pipeline = lookup(id).ok_or_else(|| {
        IndexError::illegal_argument(format!("pipeline with id [{id}] does not exist"))
    })?;
    let since = Instant::now();
    let result = pipeline.run(id, doc, env);
    env.ended(total, since, result.is_err());
    result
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
fn document(write: Write<'_>, timestamp: &str) -> Result<Document, IndexError> {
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
        timestamp.to_owned(),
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

/// The index `name` (an index or an alias), or the one that its templates would make of a new index of that name.
pub(super) fn new_or_known(engine: &Engine, name: &str) -> Option<IndexMeta> {
    let known = engine.index(name);
    known.or_else(|_| engine.new_for_write(name, b"{}")).ok()
}

/// The settings of [`new_or_known`].
pub(super) fn settings_for(engine: &Engine, name: &str) -> Option<IndexSettings> {
    new_or_known(engine, name).map(|meta| meta.settings)
}

#[cfg(test)]
mod tests;
