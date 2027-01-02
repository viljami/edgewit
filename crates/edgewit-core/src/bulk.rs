//! `_bulk` (spec §5, ADR 0007): NDJSON action and source lines, parsed one line at a time so the body can be
//! streamed, and executed in batches with one WAL fsync per index and batch.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/bulk/>

use crate::settings::Level;
use std::{collections::HashMap, sync::Arc};

use serde_json::{Map, Value};

pub use parser::{Parser, token};

use crate::{
    alias::routing::of_document,
    catalog::IndexMeta,
    data_stream::{self, Op},
    document::{self, Routed, Rules},
    engine::Engine,
    error::{ErrorKind, IndexError},
    id,
    if_match::IfMatch,
    shard::{Change, Decide, Shard, Write, Written},
    update::{Seen, UpdateRequest},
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
    fn level(self) -> Level {
        match self {
            Self::Index | Self::Create | Self::Update => Level::Write,
            Self::Delete => Level::Delete,
        }
    }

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
    Update(Box<UpdateRequest>),
    /// The source line of `index` or `create` was not valid UTF-8; the byte is its first invalid one. OpenSearch refuses
    /// such a source per item, so the operation fails to parse on its own without failing the whole `_bulk` request.
    NotUtf8(u8),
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
    /// The ingest pipeline the action line names (ADR 0042), for an `update` that of its `upsert`.
    pub pipeline: Option<String>,
    /// The custom `routing` of the action line, else of the request (ADR 0097).
    pub routing: Option<String>,
    /// The version of the document the write was made from (ADR 0105).
    pub if_match: IfMatch,
}

/// The result of one operation, for the `items` list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub action: Action,
    pub index: String,
    pub id: String,
    /// The index's shard copies for `_shards.total`; 0 when the index is missing.
    pub copies: u64,
    pub result: Result<Written, IndexError>,
    /// What an update asks to see of its document.
    pub seen: Option<Seen>,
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
    ready: Ready<'_>,
) -> Result<Vec<Item>, IndexError> {
    if !engine.is_recovered() {
        return Err(IndexError::recovering());
    }
    let mut targets: HashMap<String, Result<Target, IndexError>> = HashMap::new();
    let mut items = Vec::with_capacity(operations.len());
    let mut streams: HashMap<String, String> = HashMap::new();
    let mut batches: HashMap<(String, u32), Batch> = HashMap::new();
    for mut operation in operations {
        let target = targets
            .entry(operation.index.clone())
            .or_insert_with(|| resolve(engine, &operation.index).map(Target::new));
        if let Ok(target) = target
            && let Err(error) = enter(&target.meta, &mut operation, &mut streams)
        {
            let id = operation.id.clone().unwrap_or_default();
            items.push(item(&operation, id, 0, Err(error)));
            continue;
        }
        let id = match named(&operation) {
            Ok(id) => id,
            Err(error) => {
                items.push(item(&operation, String::new(), 0, Err(error)));
                continue;
            }
        };
        if let Ok(Target { meta, .. }) = target
            && let Err(error) = meta
                .settings
                .allow_client(&meta.name, operation.action.level())
                .and_then(|()| keep(engine, &meta.name, &mut operation))
        {
            items.push(item(&operation, id, 0, Err(error)));
            continue;
        }
        if let Payload::Update(request) = &mut operation.payload {
            request.find_script(engine.scripts())?;
        }
        if let Ok(target) = target
            && let Err(error) = map_dynamic(engine, target, &id, &operation)
        {
            items.push(item(&operation, id, 0, Err(error)));
            continue;
        }
        let routed = match target {
            Ok(target) => target
                .shard(engine, &id, operation.routing.as_deref())
                .map(|shard| (Arc::clone(&target.meta), shard, target.takes_all)),
            Err(error) => Err(error.clone()),
        };
        match routed {
            Ok((meta, shard, takes_all)) => {
                let copies = meta.settings.copies();
                let position = items.len();
                let batch = batches
                    .entry((operation.index.clone(), shard.number()))
                    .or_insert_with(|| Batch {
                        meta: Arc::clone(&meta),
                        shard: Arc::clone(&shard),
                        ops: Vec::new(),
                    });
                let payload = std::mem::replace(&mut operation.payload, Payload::None);
                let seen = match &payload {
                    Payload::Update(request) => Seen::by(request),
                    _ => None,
                };
                let again = scripted::Again::of(&payload, &operation, seen.as_ref());
                let decide = decider(
                    (Arc::clone(&meta), takes_all),
                    (id.clone(), operation.routing.clone()),
                    operation.action,
                    payload,
                    seen.clone(),
                );
                let decide = operation
                    .if_match
                    .guard(&meta, &id, shard.primary_term(), decide);
                let write = Write {
                    id: id.clone(),
                    decide,
                    generated: operation.id.is_none(),
                    routing: operation.routing.clone(),
                    keeps_routing: operation.action == Action::Update,
                    reads: operation.action == Action::Update,
                };
                batch.ops.push((position, Step { write, again }));
                // Filled in once the batch has run.
                items.push(Item {
                    seen: seen.clone(),
                    ..item(&operation, id, copies, Err(IndexError::recovering()))
                });
            }
            Err(error) => {
                items.push(item(&operation, id, 0, Err(error)));
            }
        }
    }
    write(engine, batches.into_values(), (refresh, ready), &mut items)?;
    Ok(items)
}

/// Leaves every document of the index `name` as it is, when it is immutable: `operation` then only creates one.
pub(crate) fn keep(
    engine: &Engine,
    name: &String,
    operation: &mut Operation,
) -> Result<(), IndexError> {
    if engine.catalog().is_immutable(name) {
        match operation.action {
            Action::Index => operation.action = Action::Create,
            Action::Create => {}
            Action::Update | Action::Delete => return engine.catalog().check_mutable([name]),
        }
    }
    Ok(())
}

/// The id of the document that `operation` is on, a new one if it has none.
fn named(operation: &Operation) -> Result<String, IndexError> {
    let id = operation.id.clone().map_or_else(id::document, Ok)?;
    if id.is_empty() {
        let why = "if _id is specified it must not be empty";
        return Err(IndexError::illegal_argument(why));
    }
    Ok(id)
}

/// Lets a shard take a batch, or says why not.
type Ready<'a> = &'a dyn Fn(&IndexMeta, &Shard) -> Result<(), IndexError>;

/// Writes `batches`, each once `ready` lets it, and puts what came of each operation in its place among `items`.
fn write(
    engine: &Engine,
    batches: impl Iterator<Item = Batch>,
    (refresh, ready): (bool, Ready<'_>),
    items: &mut [Item],
) -> Result<(), IndexError> {
    for Batch { meta, shard, ops } in batches {
        let (positions, ops): (Vec<usize>, Vec<Step>) = ops.into_iter().unzip();
        if let Err(error) = ready(&meta, &shard) {
            for position in positions {
                items[position].result = Err(error.clone());
            }
            continue;
        }
        for (position, result) in positions
            .into_iter()
            .zip(scripted::write(engine, &meta, &shard, ops))
        {
            items[position].result =
                result.map_err(|error| moved_away(engine, &meta, &shard, error));
        }
        if refresh {
            show(engine, &meta, &shard)?;
        }
    }
    Ok(())
}

/// Refreshes `shard`; that it fails matters only while the shard is still on this node.
fn show(engine: &Engine, meta: &IndexMeta, shard: &Shard) -> Result<(), IndexError> {
    match shard.refresh_copies() {
        Err(error) if engine.is_local(&meta.uuid, shard.number()) => Err(error.into()),
        _ => Ok(()),
    }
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

/// Maps the fields that `operation` on document `id` adds to `target` under `dynamic: true`, and keeps the index as it is
/// then.
fn map_dynamic(
    engine: &Engine,
    target: &mut Target,
    id: &str,
    operation: &Operation,
) -> Result<(), IndexError> {
    if !target.meta.mappings.may_add_fields() {
        return Ok(());
    }
    let mut routed = Routed::By(operation.routing.as_deref());
    let documents: Vec<Map<String, Value>> = match &operation.payload {
        Payload::Source(source) => document::parse(source.as_bytes())
            .ok()
            .into_iter()
            .collect(),
        Payload::Update(request) => {
            // What a script leaves is known once it has run.
            if request.script.is_some() {
                return Ok(());
            }
            routed = Routed::Part;
            request.doc.iter().chain(&request.upsert).cloned().collect()
        }
        Payload::NotUtf8(_) | Payload::None => Vec::new(),
    };
    for document in &documents {
        if let Some(mapped) = engine.map_dynamic(&target.meta, id, routed, document)? {
            *target = Target::new(mapped);
        }
    }
    Ok(())
}

/// The operations of one bulk request that go to one shard, with their item positions.
struct Batch {
    meta: Arc<IndexMeta>,
    shard: Arc<Shard>,
    ops: Vec<(usize, Step)>,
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

/// Points `operation` at `meta`, the index its name resolves to, when a data stream lets it, with the routing of an alias. `streams` holds the
/// backing index of each stream that took an operation before: OpenSearch names it in later refusals too.
fn enter(
    meta: &IndexMeta,
    operation: &mut Operation,
    streams: &mut HashMap<String, String>,
) -> Result<(), IndexError> {
    let name = &operation.index;
    let checked = data_stream::check_write(meta, name, op_of(operation));
    let routing = of_document(meta, name, operation.routing.as_deref());
    if checked.is_ok() && meta.stream() == Some(name) {
        streams.insert(name.clone(), meta.name.clone());
    }
    let index = match &checked {
        Ok(()) => Some(&meta.name),
        Err(_) => streams.get(name),
    };
    if let Some(index) = index.cloned() {
        operation.index = index;
    }
    checked?;
    operation.routing = routing?;
    Ok(())
}

/// What `operation` is to a data stream.
fn op_of(operation: &Operation) -> Op {
    match operation.action {
        Action::Index => Op::Index {
            conditional: operation.if_match.is_conditional(),
        },
        Action::Create => Op::Create,
        Action::Update | Action::Delete => Op::Change,
    }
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
        seen: None,
    }
}

/// The change one operation makes, decided from the document's current state.
fn decider(
    (meta, takes_all): (Arc<IndexMeta>, bool),
    (id, routing): (String, Option<String>),
    action: Action,
    payload: Payload,
    seen: Option<Seen>,
) -> Decide<'static> {
    Box::new(move |current| {
        let rules = Rules {
            takes_all,
            ..Rules::of(&meta).routed_by(routing.as_deref())
        };
        match (action, payload) {
            (Action::Delete, _) => Ok(Change::Delete),
            (Action::Update, Payload::Update(request)) => {
                let change = request.change(&rules, &id, current, &meta.name, &meta.uuid)?;
                if let Some(seen) = &seen {
                    seen.keep(&change, current);
                }
                Ok(change)
            }
            (Action::Index | Action::Create, Payload::NotUtf8(byte)) => Err(
                IndexError::mapper_parsing("failed to parse").with_caused_by(IndexError::of(
                    ErrorKind::JsonParseException,
                    format!("Invalid UTF-8 start byte 0x{byte:02x}"),
                )),
            ),
            (Action::Index | Action::Create, Payload::Source(source)) => {
                if source.trim().is_empty() {
                    return Err(IndexError::mapper_parsing(
                        "failed to parse, document is empty",
                    ));
                }
                let fields = document::parse(source.as_bytes())?;
                document::check(&rules, &id, &fields)?;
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
        }
    })
}

/// The document `source` as a line of a `_bulk` body. A document is stored as it was sent, and a line break in it would
/// end the line: the rest would be read as the next action, on any index. JSON has line breaks only between its tokens,
/// never within one.
#[must_use]
pub fn source_line(source: &str) -> String {
    source.replace(['\n', '\r'], " ") + "\n"
}

mod line;
mod parser;
mod scripted;
pub mod stream;
mod target;

use scripted::Step;
use target::Target;

#[cfg(test)]
mod tests;
