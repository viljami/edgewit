//! An index request: `_doc` and `_create`, with an id or without. Its pipelines run first, in a cluster on the node the
//! client asked ([`crate::cluster::ingest`]), and then the document they leave is written.

use std::sync::Arc;

use axum::{
    body::Bytes,
    http::{Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    alias::routing::of_document,
    bulk::{Action, Operation, Payload},
    catalog::IndexMeta,
    data_stream::check_write,
    document::{self, Routed, Rules},
    engine::Engine,
    error::{ErrorKind, IndexError},
    id,
    if_match::IfMatch,
    settings::Level,
    shard::{Change, Written},
    store::StoredDoc,
};
use serde_json::Value;

use super::{
    INDEX_PARAMS, Refresh, dropped, if_match,
    op_type::{self, Mode},
    read, written_response,
};
use crate::{
    active_shards::ActiveShards,
    indices::{blocking, reject_path},
    ingest::{
        Ingest,
        apply::{Ingested, Prepared, ROOM, Write},
        batch::{Batch, result, unconditional},
    },
    params, render,
    workload::busy,
};

/// The request body as text, or OpenSearch's 400 for a body that is not valid UTF-8: a `mapper_parsing_exception`
/// ("failed to parse") wrapping a `json_parse_exception`, as the oracle records for a source with an invalid byte.
fn require_utf8(body: &[u8]) -> Result<&str, IndexError> {
    std::str::from_utf8(body).map_err(|err| {
        let byte = body[err.valid_up_to()];
        IndexError::mapper_parsing("failed to parse").with_caused_by(IndexError::of(
            ErrorKind::JsonParseException,
            format!("Invalid UTF-8 start byte 0x{byte:02x}"),
        ))
    })
}

/// An index request as the handlers receive it.
pub(crate) struct IndexRequest {
    pub method: Method,
    pub index: String,
    /// `None` asks for a generated id.
    pub id: Option<String>,
    pub uri: Uri,
    pub query: Vec<(String, String)>,
    pub body: Bytes,
}

/// What an index request asks for in its URL.
pub(crate) struct Asked {
    pub mode: Mode,
    pub pretty: bool,
    condition: IfMatch,
    refresh: Refresh,
    active: ActiveShards,
    pipeline: Option<String>,
    routing: Option<String>,
}

/// What an index request writes, after its ingest pipelines.
pub(crate) enum Ready {
    Write {
        index: String,
        id: String,
        routing: Option<String>,
        source: String,
    },
    /// A pipeline split it: what writes its parts, all at position 0.
    Split(Batch),
    /// A pipeline dropped it: the index and id it had.
    Dropped(String, String),
}

impl IndexRequest {
    /// The parameters of this request to `endpoint` (`_doc` or `_create`).
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for an index or a parameter that it refuses.
    pub(crate) fn asked(&self, endpoint: Mode) -> Result<Asked, Response> {
        let query = &self.query;
        reject_path(&self.method, self.uri.path(), &self.index)?;
        let accepted = [INDEX_PARAMS, if_match::PARAMS, &[op_type::PARAM]].concat();
        params::check(&self.uri, query, &accepted)?;
        Ok(Asked {
            mode: Mode::parse(endpoint, self.id.is_some(), query)?,
            condition: if_match::parse(query)?,
            pretty: render::is_pretty(query)?,
            refresh: Refresh::parse(query)?,
            active: ActiveShards::parse(query)?,
            pipeline: params::last(query, "pipeline").map(str::to_owned),
            routing: read::routing(query),
        })
    }

    /// Runs the ingest pipelines of this request, and creates the index they leave it in when that is missing.
    ///
    /// # Errors
    ///
    /// Those of the pipelines, and a 400 for a bad id or condition, or for an index that may not be created.
    pub(crate) fn ready(
        self,
        asked: &Asked,
        ingest: &Ingest,
        engine: &Engine,
    ) -> Result<Ready, IndexError> {
        if let Some(id) = &self.id {
            id::check(id)?;
        }
        let creates = asked.mode == Mode::Create || self.id.is_none();
        asked.condition.validate(creates, self.id.is_some())?;
        let write = Write {
            index: &self.index,
            id: self.id.as_deref(),
            routing: asked.routing.as_deref(),
            source: require_utf8(&self.body)?,
            pipeline: asked.pipeline.as_deref(),
        };
        let Ingested {
            index,
            id,
            routing,
            source,
        } = match ingest.prepare(engine, write, &mut ROOM.clone())?.0 {
            Prepared::Write(document) => document,
            Prepared::Split(parts) => {
                let batch = split(parts, asked)?;
                return Ok(Ready::Split(batch.checked(engine, &ingest.auto_create)));
            }
            Prepared::Dropped { index, id } => {
                return Ok(Ready::Dropped(index, id.unwrap_or_default()));
            }
        };
        let id = match id {
            Some(id) => {
                id::check(&id)?;
                id
            }
            None => id::document()?,
        };
        asked.condition.check_alias(engine.catalog(), &index)?;
        ingest.auto_create.ensure(engine, &index)?;
        Ok(Ready::Write {
            index,
            id,
            routing,
            source,
        })
    }
}

/// The writes of `parts`, which the document of a request that asks for `asked` was split into.
fn split(parts: Vec<Ingested>, asked: &Asked) -> Result<Batch, IndexError> {
    unconditional(asked.condition)?;
    let whole = Operation {
        action: match asked.mode {
            Mode::Create => Action::Create,
            Mode::Index => Action::Index,
        },
        index: String::new(),
        id: None,
        payload: Payload::Source(String::new()),
        pipeline: None,
        routing: None,
        if_match: asked.condition.unnamed(),
    };
    let mut batch = Batch::default();
    batch.add(0, whole, Prepared::Split(parts));
    Ok(batch)
}

/// The answer to an index request whose document was split, from the `item` for it: with the status of the part that it
/// shows.
pub(crate) fn split_response(item: Value, pretty: bool) -> Response {
    let mut answer = result(item).unwrap_or_default();
    let status = answer["status"]
        .as_u64()
        .and_then(|status| u16::try_from(status).ok());
    let status = status.and_then(|status| StatusCode::from_u16(status).ok());
    if let Some(error) = answer.get_mut("error") {
        let cause = error.clone();
        error["root_cause"] = Value::Array(vec![cause]);
    } else if let Some(fields) = answer.as_object_mut() {
        fields.remove("status");
    }
    let mut response = render::json(&answer, pretty);
    *response.status_mut() = status.unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    response
}

/// Indexes the body as document `id` (generated when `None`), after its ingest pipelines.
///
/// # Errors
///
/// Those of `PUT /{index}/_doc/{id}`.
pub(super) async fn run(
    (engine, ingest): (Arc<Engine>, Ingest),
    request: IndexRequest,
    endpoint: Mode,
) -> Result<Response, Response> {
    let asked = request.asked(endpoint)?;
    let (pretty, refresh) = (asked.pretty, asked.refresh);
    let indexed = blocking(move || {
        let (index, id, routing, source) = match request.ready(&asked, &ingest, &engine)? {
            Ready::Write {
                index,
                id,
                routing,
                source,
            } => (index, id, routing, source),
            Ready::Split(batch) => {
                let mut items = crate::bulk::written(&engine, batch, refresh, &|meta, shard| {
                    meta.settings.followed(&meta.name)?;
                    busy::refuse_write()?;
                    asked.active.wait(meta, shard)
                })?;
                return Ok(Indexed::Split(items.pop().unwrap_or_default()));
            }
            Ready::Dropped(index, id) => return Ok(Indexed::Dropped(index, id)),
        };
        let Asked {
            mode, condition, ..
        } = asked;
        let (mut meta, mut shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        check_write(&meta, &index, mode.op(&condition))?;
        meta.settings.allow_client(&meta.name, Level::Write)?;
        meta.settings.followed(&meta.name)?;
        busy::refuse_write()?;
        let fields = document::parse(source.as_bytes())?;
        let by = of_document(&meta, &index, routing.as_deref())?;
        let routed = Routed::By(by.as_deref());
        if engine.map_dynamic(&meta, &id, routed, &fields)?.is_some() {
            (meta, shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        }
        let routing = by;
        document::check(
            &Rules::of(&meta).routed_by(routing.as_deref()),
            &id,
            &fields,
        )?;
        asked.active.wait(&meta, &shard)?;
        let creates = mode == Mode::Create || engine.catalog().is_immutable(&meta.name);
        let index = |current: Option<&StoredDoc>| match (creates, current) {
            (true, Some(current)) => Err(IndexError::document_exists(
                &id,
                current.version,
                &meta.name,
                &meta.uuid,
            )),
            _ => Ok(Change::Index(source)),
        };
        let index = condition.guard(&meta, &id, shard.primary_term(), Box::new(index));
        let written = shard.write_routed(&id, routing.clone(), index)?;
        refresh.apply(&shard)?;
        Ok(Indexed::Written(Box::new(meta), (id, routing), written))
    })
    .await?;
    Ok(match indexed {
        Indexed::Written(meta, (id, routing), written) => {
            let document = (id.as_str(), routing.as_deref());
            written_response(&meta, document, written, refresh, pretty, None)
        }
        Indexed::Split(item) => split_response(item, pretty),
        Indexed::Dropped(index, id) => render::json(&dropped(&index, &id), pretty),
    })
}

/// What became of an indexed document.
enum Indexed {
    /// With its id and custom `routing`.
    Written(Box<IndexMeta>, (String, Option<String>), Written),
    /// An ingest pipeline split it: its item, as that of a `_bulk`.
    Split(Value),
    /// An ingest pipeline dropped it: the index and id it had.
    Dropped(String, String),
}

#[cfg(test)]
mod tests;
