//! Running pipelines on writes (ADR 0042): an `index` or `create` runs the pipeline it names (the `pipeline`
//! parameter, or the bulk action's), else the index's `index.default_pipeline`, and then its
//! `index.final_pipeline`, as OpenSearch's `IngestService` resolves them. `_none` names no pipeline. Date math in an
//! `_index` the first pipeline sets is resolved before the final pipeline is looked up (ADR 0043).

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Instant,
};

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
use serde_json::{Map, Value, json};

use super::{Ingest, Stage};
use crate::{auto_create::AutoCreate, documents::Refresh, security::bodies};

/// What a write does after its pipelines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prepared {
    /// Writes `source` to `index` as `id`, generated when `None`.
    Write {
        index: String,
        id: Option<String>,
        routing: Option<String>,
        source: String,
    },
    /// A pipeline dropped the document: nothing is written.
    Dropped { index: String, id: Option<String> },
}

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
    /// Runs the pipelines of `write`; also whether any ran.
    ///
    /// # Errors
    ///
    /// A missing pipeline, a source that is not an object, a processor's failure, an empty id, a final pipeline that changes the
    /// index, or an index that the caller may not write to.
    pub fn prepare(
        &self,
        engine: &Engine,
        write: Write<'_>,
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
        let source: Map<String, Value> = match serde_json::from_str(write.source) {
            Ok(Value::Object(map)) => map,
            _ => {
                return Err(IndexError::parse(
                    "the document source must be a JSON object to run an ingest pipeline",
                ));
            }
        };
        let mut doc = Document::new(
            source,
            &[
                ("_index", Some(write.index.to_owned())),
                ("_id", write.id.map(str::to_owned)),
                ("_routing", write.routing.map(str::to_owned)),
            ],
            edgewit_core::ingest::timestamp(),
        );
        let lookup = |id: &str| self.pipelines.pipeline(id).ok().flatten();
        let mut env = Env {
            pipelines: &lookup,
            running: Vec::new(),
            trace: None,
        };
        let mut last = last;
        if let Some(id) = &first {
            if run(&lookup, id, &mut doc, &mut env)? == Flow::Drop {
                return Ok((dropped(&mut doc, write), true));
            }
            resolve_date_math(&mut doc)?;
            // A pipeline that moved the document to another index runs that index's final pipeline instead.
            let index = current_index(&doc);
            if index != write.index {
                last = final_pipeline(settings_for(engine, &index).as_ref());
            }
        }
        if let Some(id) = &last {
            let before = current_index(&doc);
            if run(&lookup, id, &mut doc, &mut env)? == Flow::Drop {
                return Ok((dropped(&mut doc, write), true));
            }
            if current_index(&doc) != before {
                return Err(IndexError::of(
                    ErrorKind::IllegalStateException,
                    format!("FINAL pipeline [{id}] can't change the target index"),
                ));
            }
        }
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
        let source = Value::Object(doc.into_ctx()).to_string();
        let prepared = Prepared::Write {
            index,
            id,
            routing,
            source,
        };
        Ok((prepared, true))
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
        use edgewit_core::bulk::{Action, Payload};
        let started = Instant::now();
        let mut batch = Batch::default();
        let mut ran = false;
        for (position, mut operation) in operations.into_iter().enumerate() {
            let Payload::Source(source) = &operation.payload else {
                batch.write.push((position, operation));
                continue;
            };
            if !matches!(operation.action, Action::Index | Action::Create) {
                batch.write.push((position, operation));
                continue;
            }
            let write = Write {
                index: &operation.index,
                id: operation.id.as_deref(),
                routing: operation.routing.as_deref(),
                source,
                pipeline: operation.pipeline.as_deref().or(requested),
            };
            match self.prepare(engine, write) {
                Ok((prepared, any)) => {
                    ran |= any;
                    match prepared {
                        Prepared::Write {
                            index,
                            id,
                            routing,
                            source,
                        } => {
                            operation.routing = routing;
                            operation.index = index;
                            operation.id = id;
                            operation.payload = Payload::Source(source);
                            batch.write.push((position, operation));
                        }
                        Prepared::Dropped { index, id } => batch.done.push((
                            position,
                            Done::Dropped {
                                action: operation.action,
                                index,
                                id: id.unwrap_or_default(),
                            },
                        )),
                    }
                }
                Err(error) => {
                    ran = true;
                    batch.done.push((position, Done::failed(operation, error)));
                }
            }
        }
        batch.took = ran.then(|| started.elapsed());
        batch
    }
}

/// A bulk batch after its pipelines.
#[derive(Debug, Default)]
pub struct Batch {
    /// The operations to write, by position in the batch.
    pub write: Vec<(usize, edgewit_core::bulk::Operation)>,
    /// The operations that end here, by position.
    pub done: Vec<(usize, Done)>,
    /// How long the pipelines took, when any ran.
    pub took: Option<std::time::Duration>,
}

impl Batch {
    /// Fails the operations whose id, which a pipeline may have given, OpenSearch refuses: as a line of a `_bulk` body
    /// it would refuse the others too.
    pub(crate) fn check_ids(&mut self) {
        for (position, operation) in std::mem::take(&mut self.write) {
            let checked = operation
                .id
                .as_deref()
                .map_or(Ok(()), edgewit_core::id::check);
            match checked {
                Ok(()) => self.write.push((position, operation)),
                Err(error) => self.done.push((position, Done::failed(operation, error))),
            }
        }
    }

    /// Creates the missing indices the operations ask for (ADR 0124). The operations on one that is refused fail,
    /// deletes included, as in OpenSearch; deletes alone ask for no index.
    pub(crate) fn create_missing(&mut self, engine: &Engine, auto_create: &AutoCreate) {
        use edgewit_core::bulk::Action;
        let asked: BTreeSet<&str> = self
            .write
            .iter()
            .filter(|(_, operation)| operation.action != Action::Delete)
            .map(|(_, operation)| operation.index.as_str())
            .collect();
        let refused: HashMap<String, IndexError> = asked
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), auto_create.ensure(engine, name).err()?)))
            .collect();
        if refused.is_empty() {
            return;
        }
        for (position, operation) in std::mem::take(&mut self.write) {
            match refused.get(&operation.index) {
                None => self.write.push((position, operation)),
                Some(error) => self
                    .done
                    .push((position, Done::failed(operation, error.clone()))),
            }
        }
    }
}

/// An operation that ends in its pipelines, or whose index may not be created.
#[derive(Debug)]
pub enum Done {
    Failed(edgewit_core::bulk::Item),
    Dropped {
        action: edgewit_core::bulk::Action,
        index: String,
        id: String,
    },
}

impl Done {
    fn failed(operation: edgewit_core::bulk::Operation, error: IndexError) -> Self {
        Self::Failed(edgewit_core::bulk::Item {
            action: operation.action,
            index: operation.index,
            id: operation.id.unwrap_or_default(),
            copies: 0,
            result: Err(error),
        })
    }

    /// Its entry in the `items` of a `_bulk` answer.
    pub(crate) fn render(self) -> Value {
        match self {
            // An error says nothing about a refresh.
            Self::Failed(item) => crate::bulk::render_item(item, Refresh::No),
            Self::Dropped { action, index, id } => {
                let mut fields = crate::documents::dropped(&index, &id);
                fields["status"] = 200.into();
                json!({action.as_str(): fields})
            }
        }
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
    Prepared::Write {
        index: write.index.to_owned(),
        id: write.id.map(str::to_owned),
        routing: write.routing.map(str::to_owned),
        source: write.source.to_owned(),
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
