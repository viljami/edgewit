//! `_bulk` (spec §5, ADR 0007): NDJSON action and source lines, parsed one line at a time so the body can be
//! streamed, and executed in batches with one WAL fsync per index and batch.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/bulk/>

use std::{collections::HashMap, sync::Arc};

use serde_json::{Map, Value};

use self::line::ActionLine;
use crate::{
    catalog::IndexMeta,
    document,
    engine::Engine,
    error::{ErrorKind, IndexError},
    id,
    shard::{Change, Decide, Shard, Write, Written},
    update::UpdateRequest,
};

/// A bulk action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Index,
    Create,
    Update,
    Delete,
}

impl Action {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "index" => Self::Index,
            "create" => Self::Create,
            "update" => Self::Update,
            "delete" => Self::Delete,
            _ => return None,
        })
    }
}

/// What an operation does besides its action: the document, or the update request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Payload {
    /// The source line of `index` or `create`, as sent.
    Source(String),
    Update(UpdateRequest),
    None,
}

/// One parsed operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub action: Action,
    pub index: String,
    /// `None` for an `index` or `create` that asks for a generated id.
    pub id: Option<String>,
    pub payload: Payload,
    /// The ingest pipeline the action line names for an `index` or `create` (ADR 0042).
    pub pipeline: Option<String>,
    /// The custom `routing` of the action line, else of the request (ADR 0097).
    pub routing: Option<String>,
}

/// The metadata of an action line.
#[derive(Debug, Default)]
struct Metadata {
    index: Option<String>,
    id: Option<String>,
    pipeline: Option<String>,
    routing: Option<String>,
}

/// Turns NDJSON lines into operations, one line at a time.
#[derive(Debug)]
pub struct Parser {
    default_index: Option<String>,
    /// The request's `routing`, for action lines that give none.
    default_routing: Option<String>,
    line: usize,
    /// An action line waiting for its source line.
    pending: Option<(Action, Metadata)>,
}

impl Parser {
    /// A parser for `POST /_bulk` (`default_index` `None`) or `POST /{index}/_bulk`.
    #[must_use]
    pub fn new(default_index: Option<String>) -> Self {
        Self {
            default_index,
            default_routing: None,
            line: 0,
            pending: None,
        }
    }

    /// The parser with the request's `routing` for action lines that give none (ADR 0097).
    #[must_use]
    pub fn with_routing(mut self, routing: Option<String>) -> Self {
        self.default_routing = routing.filter(|routing| !routing.is_empty());
        self
    }

    /// Reads the next line (without its `\n`). Returns the operation it completes, if any.
    ///
    /// # Errors
    ///
    /// OpenSearch's request-level errors: a malformed action line, an unknown action or metadata field, a missing
    /// index, an id over 512 bytes, or an update body it cannot parse. The whole request fails with them.
    pub fn line(&mut self, text: &str) -> Result<Option<Operation>, IndexError> {
        self.line += 1;
        if let Some((action, metadata)) = self.pending.take() {
            return self.complete(action, metadata, text).map(Some);
        }
        if text.trim().is_empty() {
            return Ok(None);
        }
        let (action, metadata) = self.action(text)?;
        if action == Action::Delete {
            return self.complete(action, metadata, "").map(Some);
        }
        self.pending = Some((action, metadata));
        Ok(None)
    }

    fn action(&self, text: &str) -> Result<(Action, Metadata), IndexError> {
        let line = self.line;
        let first = serde_json::from_str::<ActionLine>(text).map_err(|err| {
            IndexError::of(
                ErrorKind::JsonParseException,
                format!("failed to parse action/metadata line [{line}]: {err}"),
            )
        })?;
        let (name, metadata) = match first {
            ActionLine::First(name, metadata) => (name, metadata),
            ActionLine::Empty => {
                return Err(IndexError::illegal_argument(format!(
                    "Malformed action/metadata line [{line}], expected FIELD_NAME but found [END_OBJECT]"
                )));
            }
            ActionLine::Other(token) => {
                return Err(IndexError::illegal_argument(format!(
                    "Malformed action/metadata line [{line}], expected START_OBJECT but found [{token}]"
                )));
            }
        };
        let Some(action) = Action::named(&name) else {
            return Err(IndexError::illegal_argument(format!(
                "Malformed action/metadata line [{line}], expected one of [create, delete, index, update] but \
                 found [{name}]"
            )));
        };
        let Value::Object(metadata) = metadata else {
            return Err(IndexError::illegal_argument(format!(
                "Malformed action/metadata line [{line}], expected START_OBJECT but found [{}]",
                token(&metadata)
            )));
        };
        Ok((action, self.metadata(metadata)?))
    }

    fn metadata(&self, metadata: Map<String, Value>) -> Result<Metadata, IndexError> {
        let mut out = Metadata::default();
        for (key, value) in metadata {
            let text = match &value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            match key.as_str() {
                "_index" => out.index = Some(text),
                "_id" => out.id = Some(text),
                "pipeline" => out.pipeline = Some(text),
                "routing" => out.routing = Some(text),
                _ => {
                    return Err(IndexError::illegal_argument(format!(
                        "Action/metadata line [{}] contains an unknown parameter [{key}]",
                        self.line
                    )));
                }
            }
        }
        Ok(out)
    }

    fn complete(
        &self,
        action: Action,
        metadata: Metadata,
        source: &str,
    ) -> Result<Operation, IndexError> {
        let Metadata {
            index,
            id,
            pipeline,
            routing,
        } = metadata;
        let index = index
            .or_else(|| self.default_index.clone())
            .ok_or_else(|| IndexError::validation("index is missing"))?;
        if let Some(id) = &id {
            id::check(id)?;
        } else if matches!(action, Action::Update | Action::Delete) {
            return Err(IndexError::validation("id is missing"));
        }
        let payload = match action {
            Action::Index | Action::Create => Payload::Source(source.to_owned()),
            Action::Update => Payload::Update(UpdateRequest::parse(source)?),
            Action::Delete => Payload::None,
        };
        Ok(Operation {
            action,
            index,
            id,
            payload,
            pipeline: pipeline.filter(|_| matches!(action, Action::Index | Action::Create)),
            routing: routing
                .filter(|routing| !routing.is_empty())
                .or_else(|| self.default_routing.clone()),
        })
    }

    /// Whether an action line is still waiting for its source line: OpenSearch drops it.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        self.pending.is_some()
    }
}

/// The parser token OpenSearch names for a value.
#[must_use]
pub fn token(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
    }
}

/// The result of one operation, for the `items` list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub action: Action,
    pub index: String,
    pub id: String,
    /// The index's shard copies (`1 + number_of_replicas`) for `_shards.total`; 0 when the index is missing.
    pub copies: u64,
    pub result: Result<Written, IndexError>,
}

/// Runs `operations` in order and returns one item each. Operations on one shard go to it as one batch
/// (one WAL append and fsync), once `ready` lets it (`wait_for_active_shards`); when it refuses, every operation of
/// that batch fails with its error. With `refresh`, every index written to is refreshed before this returns.
///
/// # Errors
///
/// `cluster_block_exception` before recovery ends; any other failure belongs to its item.
pub fn execute(
    engine: &Engine,
    operations: Vec<Operation>,
    refresh: bool,
    ready: &dyn Fn(&IndexMeta, &Shard) -> Result<(), IndexError>,
) -> Result<Vec<Item>, IndexError> {
    if !engine.is_recovered() {
        return Err(IndexError::recovering());
    }
    // Shared, not copied, by every operation on the index: its mappings can be large.
    let mut targets: HashMap<String, Result<Arc<IndexMeta>, IndexError>> = HashMap::new();
    let mut items = Vec::with_capacity(operations.len());
    let mut batches: HashMap<(String, u32), Batch> = HashMap::new();
    for mut operation in operations {
        let target = targets
            .entry(operation.index.clone())
            .or_insert_with(|| resolve(engine, &operation.index).map(Arc::new));
        let id = match operation.id.clone().map_or_else(id::document, Ok) {
            Ok(id) => id,
            Err(err) => {
                items.push(item(&operation, String::new(), 0, Err(err.into())));
                continue;
            }
        };
        if let Ok(meta) = target
            && operation.action != Action::Delete
            && let Err(error) = meta.settings.writable(&meta.name)
        {
            items.push(item(&operation, id, 0, Err(error)));
            continue;
        }
        if let Ok(meta) = target
            && let Err(error) = map_dynamic(engine, meta, &id, &operation.payload)
        {
            items.push(item(&operation, id, 0, Err(error)));
            continue;
        }
        let routed = match target {
            Ok(meta) => engine
                .shard_routed(meta, &id, operation.routing.as_deref())
                .map(|shard| (Arc::clone(meta), shard)),
            Err(error) => Err(error.clone()),
        };
        match routed {
            Ok((meta, shard)) => {
                let copies = 1 + u64::from(meta.settings.number_of_replicas);
                let payload = std::mem::replace(&mut operation.payload, Payload::None);
                let decide = decider(Arc::clone(&meta), id.clone(), operation.action, payload);
                batches
                    .entry((operation.index.clone(), shard.number()))
                    .or_insert_with(|| Batch {
                        meta,
                        shard,
                        ops: Vec::new(),
                    })
                    .ops
                    .push((
                        items.len(),
                        Write {
                            id: id.clone(),
                            decide,
                            generated: operation.id.is_none(),
                            routing: operation.routing.clone(),
                        },
                    ));
                // Filled in once the batch has run.
                items.push(item(&operation, id, copies, Err(IndexError::recovering())));
            }
            Err(error) => {
                items.push(item(&operation, id, 0, Err(error)));
            }
        }
    }
    for Batch { meta, shard, ops } in batches.into_values() {
        let (positions, ops): (Vec<usize>, Vec<Write<'static>>) = ops.into_iter().unzip();
        if let Err(error) = ready(&meta, &shard) {
            for position in positions {
                items[position].result = Err(error.clone());
            }
            continue;
        }
        for (position, result) in positions.into_iter().zip(shard.write_all(ops)) {
            items[position].result =
                result.map_err(|error| moved_away(engine, &meta, &shard, error));
        }
        if refresh
            && let Err(error) = shard.refresh_copies()
            && engine.is_local(&meta.uuid, shard.number())
        {
            return Err(error.into());
        }
    }
    Ok(items)
}

/// `error`, or, when the cluster gave `shard` to another node while the write ran here (its files may be gone), the
/// `unavailable_shards_exception` the coordinating node retries on the primary's new node, as OpenSearch does.
fn moved_away(engine: &Engine, meta: &IndexMeta, shard: &Shard, error: IndexError) -> IndexError {
    if error.kind != ErrorKind::IoException || engine.is_local(&meta.uuid, shard.number()) {
        return error;
    }
    IndexError {
        reason: format!(
            "[{}][{}] this node no longer holds the primary",
            meta.name,
            shard.number()
        ),
        ..IndexError::shard_unavailable(&meta.name, shard.number())
    }
}

/// Maps the fields `payload` of document `id` adds to `meta` under `dynamic: true`, and keeps `meta` as it is then.
fn map_dynamic(
    engine: &Engine,
    meta: &mut Arc<IndexMeta>,
    id: &str,
    payload: &Payload,
) -> Result<(), IndexError> {
    if !meta.mappings.may_add_fields() {
        return Ok(());
    }
    let documents: Vec<Map<String, Value>> = match payload {
        Payload::Source(source) => document::parse(source.as_bytes())
            .ok()
            .into_iter()
            .collect(),
        Payload::Update(request) => request.doc.iter().chain(&request.upsert).cloned().collect(),
        Payload::None => Vec::new(),
    };
    for document in &documents {
        if let Some(mapped) = engine.map_dynamic(meta, id, document)? {
            *meta = Arc::new(mapped);
        }
    }
    Ok(())
}

/// The operations of one bulk request that go to one shard, with their item positions.
struct Batch {
    meta: Arc<IndexMeta>,
    shard: Arc<Shard>,
    ops: Vec<(usize, Write<'static>)>,
}

/// The index an operation writes to. A name no index can have is reported as OpenSearch reports it, in place of
/// "no such index".
fn resolve(engine: &Engine, name: &str) -> Result<IndexMeta, IndexError> {
    engine.index(name).map_err(|error| {
        if error.kind != ErrorKind::IndexNotFoundException {
            return error;
        }
        crate::name::validate(name).map_or_else(
            |invalid| IndexError {
                index_uuid: Some("_na_".to_owned()),
                ..invalid
            },
            |()| error,
        )
    })
}

fn item(
    operation: &Operation,
    id: String,
    copies: u64,
    result: Result<Written, IndexError>,
) -> Item {
    Item {
        action: operation.action,
        index: operation.index.clone(),
        id,
        copies,
        result,
    }
}

/// The change one operation makes, decided from the document's current state.
fn decider(meta: Arc<IndexMeta>, id: String, action: Action, payload: Payload) -> Decide<'static> {
    Box::new(move |current| match (action, payload) {
        (Action::Delete, _) => Ok(Change::Delete),
        (Action::Update, Payload::Update(request)) => {
            request.change(&meta.mappings, &id, current, &meta.name, &meta.uuid)
        }
        (Action::Index | Action::Create, Payload::Source(source)) => {
            if source.trim().is_empty() {
                return Err(IndexError::mapper_parsing(
                    "failed to parse, document is empty",
                ));
            }
            let fields = document::parse(source.as_bytes())?;
            document::check(&meta.mappings, &id, &fields)?;
            match (action, current) {
                (Action::Create, Some(current)) => Err(IndexError::document_exists(
                    &id,
                    current.version,
                    &meta.name,
                    &meta.uuid,
                )),
                _ => Ok(Change::Index(source)),
            }
        }
        _ => Err(IndexError::illegal_argument(
            "bulk operation without its payload",
        )),
    })
}

mod line;
#[cfg(test)]
mod tests;
