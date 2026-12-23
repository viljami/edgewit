//! An index request: `_doc` and `_create`, with an id or without. Its pipelines run first, in a cluster on the node the
//! client asked ([`crate::cluster::ingest`]), and then the document they leave is written.

use std::sync::Arc;

use axum::{
    body::Bytes,
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    alias::routing::of_document,
    catalog::IndexMeta,
    data_stream::check_write,
    document::{self, Rules},
    engine::Engine,
    error::IndexError,
    id,
    if_match::IfMatch,
    settings::Level,
    shard::{Change, Written},
    store::StoredDoc,
};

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
        apply::{Prepared, Write},
    },
    params, render,
};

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
        asked.condition.validate(creates)?;
        let write = Write {
            index: &self.index,
            id: self.id.as_deref(),
            routing: asked.routing.as_deref(),
            source: &String::from_utf8_lossy(&self.body),
            pipeline: asked.pipeline.as_deref(),
        };
        let (index, id, routing, source) = match ingest.prepare(engine, write)?.0 {
            Prepared::Write {
                index,
                id,
                routing,
                source,
            } => (index, id, routing, source),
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
        ingest.auto_create.ensure(engine, &index)?;
        Ok(Ready::Write {
            index,
            id,
            routing,
            source,
        })
    }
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
            Ready::Dropped(index, id) => return Ok(Indexed::Dropped(index, id)),
        };
        let Asked {
            mode, condition, ..
        } = asked;
        let (mut meta, mut shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        check_write(&meta, &index, mode.op(&condition))?;
        meta.settings.allow(&meta.name, Level::Write)?;
        meta.settings.followed(&meta.name)?;
        let fields = document::parse(source.as_bytes())?;
        if engine.map_dynamic(&meta, &id, &fields)?.is_some() {
            (meta, shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        }
        document::check(&Rules::of(&meta), &id, &fields)?;
        let routing = of_document(&meta, &index, routing.as_deref())?;
        asked.active.wait(&meta, &shard)?;
        let index = |current: Option<&StoredDoc>| match (mode, current) {
            (Mode::Create, Some(current)) => Err(IndexError::document_exists(
                &id,
                current.version,
                &meta.name,
                &meta.uuid,
            )),
            _ => Ok(Change::Index(source)),
        };
        let index = condition.guard(&meta, &id, shard.primary_term(), Box::new(index));
        let written = shard.write_routed(&id, routing, index)?;
        refresh.apply(&shard)?;
        Ok(Indexed::Written(Box::new(meta), id, written))
    })
    .await?;
    Ok(match indexed {
        Indexed::Written(meta, id, written) => {
            written_response(&meta, &id, written, refresh, pretty, None)
        }
        Indexed::Dropped(index, id) => render::json(&dropped(&index, &id), pretty),
    })
}

/// What became of an indexed document.
enum Indexed {
    Written(Box<IndexMeta>, String, Written),
    /// An ingest pipeline dropped it: the index and id it had.
    Dropped(String, String),
}
