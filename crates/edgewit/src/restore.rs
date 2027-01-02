//! `POST /_snapshot/{repository}/{snapshot}/_restore` (ADR 0025): creates each selected index of a snapshot again,
//! under its own name or a renamed one, and writes its documents back through `_bulk`. In a cluster the coordinating
//! node does it all: it creates the indices through the manager and writes through the cluster's `_bulk`. With
//! `include_global_state` it first puts the snapshot's global state back (ADR 0067); in a cluster the restore runs on
//! the manager, which publishes it.
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/restore-snapshot/>

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::snapshot::store::Store;
use edgewit_core::{
    bulk::{Action, Operation, Payload},
    catalog::glob_matches,
    create_body::raise_limits,
    data_stream::{self, Backing},
    engine::{Engine, peers::Peers},
    error::{ErrorKind, IndexError},
    if_match::IfMatch,
    reindex::Applied,
    snapshot::layout::{self, Info},
};
use regex::Regex;
use serde_json::{Value, json};

use crate::{
    cluster::Cluster,
    error::OpenSearchError,
    indices::blocking,
    node::Node,
    params, render,
    security::{Caller, restrictions::refuse_restore},
    snapshot_create,
    snapshot_patterns::Patterns,
};

/// Documents per `_bulk` request.
const BATCH: usize = 1000;

/// Chunks of a snapshot read at a time: about 1,024 documents each, and at most 8 MB.
const CHUNKS: usize = 4;

/// Handles `POST /_snapshot/{repository}/{snapshot}/_restore`.
///
/// # Errors
///
/// 400 for a bad parameter or body, 404 for a missing repository, snapshot or index of the snapshot, 500 when a
/// restored index would replace one that exists (nothing is restored then).
#[utoipa::path(
    post,
    path = "/_snapshot/{repository}/{snapshot}/_restore",
    params(
        ("repository" = String, Path, description = "The repository."),
        ("snapshot" = String, Path, description = "The snapshot to restore."),
    ),
    responses((status = 200, description = "The restored indices and shards, or `accepted`."))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    (State(cluster), caller): (State<Option<Arc<Cluster>>>, Option<Extension<Caller>>),
    Path((repository, name)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(
        &uri,
        &query,
        &[
            "cluster_manager_timeout",
            "master_timeout",
            "wait_for_completion",
        ],
    )?;
    let pretty = render::is_pretty(&query)?;
    let wait = params::boolean(&query, "wait_for_completion")?.unwrap_or(false);
    let body: Value = if body.iter().all(u8::is_ascii_whitespace) {
        json!({})
    } else {
        serde_json::from_slice(&body).map_err(|_| {
            OpenSearchError::from(IndexError::parse("failed to parse the request body"))
        })?
    };
    let rename = rename(&body)?;
    let searched = searchable::asked(&body).map_err(OpenSearchError::from)?;
    let (restored, (shards, failed)) = blocking(move || {
        let location = engine.repositories().for_restores(&repository)?;
        let info = engine.repositories().snapshot(&location, &repository, &name)?;
        if info.in_progress {
            return Err(whole::refused(&repository, &info, "unsupported snapshot state [IN_PROGRESS]"));
        }
        if searched {
            searchable::check((&node, cluster.as_deref()), (&repository, &info), &body)?;
        }
        let plan = plan(&info, &body, rename.as_ref(), &repository)?;
        let partial = snapshot_create::flag(&body, "partial", false)?;
        let mut failed = 0;
        for Step { source, target, .. } in &plan {
            failed += whole::missing(&location, (&repository, &info), source, partial)?;
            engine.catalog().check_mutable([target])?;
            if let Some(Extension(caller)) = &caller {
                refuse_restore(caller, target)?;
            }
            if engine.catalog().get(target).is_some() {
                return Err(whole::refused(
                    &repository,
                    &info,
                    &format!(
                        "cannot restore index [{target}] because an open index with same name \
                         already exists in the cluster. Either close or delete the existing index or restore the \
                         index under a different name by providing a rename pattern and replacement name"
                    ),
                ));
            }
        }
        if body["include_global_state"].as_bool().unwrap_or(false) {
            let files = crate::global_state::load(&location, &name)?;
            match engine.peers() {
                Some(peers) => peers.put_files(&files).map_err(|reason| {
                    IndexError::of(
                        ErrorKind::SnapshotRestoreException,
                        format!("[{repository}:{name}] cannot restore the global state: {reason}"),
                    )
                })?,
                None => crate::global_state::apply(&engine, &node, &files)?,
            }
        }
        let include_aliases = body["include_aliases"].as_bool().unwrap_or(true);
        let mut created = Vec::new();
        let mut restore = || -> Result<u64, IndexError> {
            let mut shards = 0;
            for Step { source, target, .. } in &plan {
                let index_body = index_body(&info.indices[source], &body, include_aliases);
                shards += if searched {
                    let of = (&*repository, &info);
                    searchable::restore(&engine, of, (source, target), index_body)
                        .inspect(|_| created.push(target.clone()))?
                } else {
                    restore_index(&engine, &location, &info, (source, target), &index_body, &mut created)?
                };
            }
            let restored = plan
                .iter()
                .filter(|step| step.of_stream)
                .map(|step| (&step.source, step.target.as_str()));
            adopt_streams(&engine, &info, restored, include_aliases)?;
            Ok(shards)
        };
        let shards = restore().inspect_err(|_| whole::undo(&engine, &created))?;
        let restored: Vec<_> = plan.into_iter().map(|step| step.target).collect();
        Ok((restored, (shards, failed)))
    })
    .await?;
    let answer = if wait {
        json!({"snapshot": {"snapshot": name_of(&uri), "indices": restored, "shards": {
            "total": shards + failed, "failed": failed, "successful": shards,
        }}})
    } else {
        json!({"accepted": true})
    };
    Ok(render::json(&answer, pretty))
}

/// Makes data streams again of the restored backing indices of `info`, each given with the name it has now. One whose
/// new name is no longer a backing index's stays an index. A stream gets its aliases back with `include_aliases`.
///
/// # Errors
///
/// Those of [`crate::data_streams::adopt`].
pub(crate) fn adopt_streams<'a>(
    engine: &Engine,
    info: &Info,
    restored: impl Iterator<Item = (&'a String, &'a str)>,
    include_aliases: bool,
) -> Result<(), IndexError> {
    let mut streams: BTreeMap<String, (Backing, Vec<String>)> = BTreeMap::new();
    for (source, target) in restored {
        let Some(backing) = &info.indices[source].data_stream else {
            continue;
        };
        // An index with a name of its own is one of the stream's as long as it keeps that name.
        let own = (source == target).then_some(backing.stream.as_str());
        let Some(stream) = data_stream::stream_of(target).or(own) else {
            continue;
        };
        let mut backing = Backing {
            stream: stream.to_owned(),
            ..backing.clone()
        };
        if !include_aliases {
            backing.aliases.clear();
        }
        let (_, names) = streams
            .entry(stream.to_owned())
            .or_insert_with(|| (backing, Vec::new()));
        names.push(target.to_owned());
    }
    for (backing, names) in streams.into_values() {
        crate::data_streams::adopt(engine, backing, names)?;
    }
    Ok(())
}

/// Restores the snapshot index `source` as `target`: creates it from `body` unless it exists, then writes every
/// document of the snapshot into it and gives it its blocks and
/// pipelines, so running it again after a failure completes it. Returns the shards written, and adds `target` to
/// `created` when it did not exist.
///
/// # Errors
///
/// The index cannot be created, a shard cannot be read, or a document cannot be written.
pub(crate) fn restore_index(
    engine: &Engine,
    location: &dyn Store,
    info: &Info,
    (source, target): (&str, &str),
    body: &Value,
    created: &mut Vec<String>,
) -> Result<u64, IndexError> {
    let mut body = body.clone();
    let held = last::take(&mut body);
    match engine.catalog().get(target) {
        // These come last, so the documents are in already.
        Some(done) if last::any(&done.settings) => {
            return Ok(u64::from(info.indices[source].shards));
        }
        Some(_) => {}
        None => {
            raise_limits(&mut body)?;
            create_as_is(engine, target, &body)?;
            created.push(target.to_owned());
        }
    }
    let mut shards = 0;
    for number in 0..info.indices[source].shards {
        if layout::has_shard(location, &info.snapshot, source, number) {
            layout::read_in_parts(
                location,
                (&info.snapshot, source, number),
                CHUNKS,
                |records| write(engine, target, records),
            )?;
            shards += 1;
        }
    }
    last::put(engine, target, &held)?;
    Ok(shards)
}

/// The snapshot's name, from the request path.
fn name_of(uri: &Uri) -> String {
    let segments: Vec<&str> = uri.path().split('/').collect();
    segments
        .get(segments.len().saturating_sub(2))
        .map(|name| (*name).to_owned())
        .unwrap_or_default()
}

/// `rename_pattern` and `rename_replacement`, when both are set.
fn rename(body: &Value) -> Result<Option<(Regex, String)>, OpenSearchError> {
    let (Some(pattern), Some(replacement)) = (
        body["rename_pattern"].as_str(),
        body["rename_replacement"].as_str(),
    ) else {
        return Ok(None);
    };
    let regex = Regex::new(pattern).map_err(|err| {
        OpenSearchError::illegal_argument(format!("invalid rename_pattern [{pattern}]: {err}"))
    })?;
    Ok(Some((regex, replacement.to_owned())))
}

/// One index of a restore.
struct Step {
    source: String,
    target: String,
    /// Whether the request selects its data stream, which is then restored with it.
    of_stream: bool,
}

/// Each snapshot index to restore and the name it gets.
fn plan(
    info: &Info,
    body: &Value,
    rename: Option<&(Regex, String)>,
    repository: &str,
) -> Result<Vec<Step>, IndexError> {
    let patterns: Vec<String> = match &body["indices"] {
        Value::String(list) if !list.is_empty() => list.split(',').map(str::to_owned).collect(),
        Value::Array(list) if !list.is_empty() => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => vec!["*".to_owned()],
    };
    let ignore_unavailable = body["ignore_unavailable"].as_bool().unwrap_or(false);
    let Patterns { chosen, excluded } = Patterns::of(&patterns);
    let mut plan: Vec<Step> = Vec::new();
    for pattern in chosen {
        for (name, of_stream) in matching(info, pattern, repository, ignore_unavailable)? {
            if plan.iter().any(|step| step.source == *name) {
                continue;
            }
            let target =
                rename.map_or_else(|| name.clone(), |rename| renamed(name, of_stream, rename));
            plan.push(Step {
                source: name.clone(),
                target,
                of_stream,
            });
        }
    }
    for pattern in excluded {
        let out = matching(info, pattern, repository, ignore_unavailable)?;
        plan.retain(|step| !out.iter().any(|(name, _)| **name == step.source));
    }
    Ok(plan)
}

/// The indices of a snapshot that `pattern` names, each with whether it does so by its data stream.
fn matching<'a>(
    info: &'a Info,
    pattern: &str,
    repository: &str,
    ignore_unavailable: bool,
) -> Result<Vec<(&'a String, bool)>, IndexError> {
    let by_stream = |index: &layout::Index| {
        let backing = index.data_stream.as_ref();
        backing.is_some_and(|backing| glob_matches(pattern, &backing.stream))
    };
    let matching: Vec<(&String, bool)> = info
        .indices
        .iter()
        .map(|(name, index)| (name, by_stream(index)))
        .filter(|(name, of_stream)| *of_stream || glob_matches(pattern, name))
        .collect();
    if matching.is_empty() && !pattern.contains('*') && !ignore_unavailable {
        return Err(IndexError::of(
            ErrorKind::SnapshotRestoreException,
            format!(
                "[{repository}:{}/{}] index [{pattern}] not found",
                info.snapshot, info.uuid
            ),
        ));
    }
    Ok(matching)
}

/// The name `name` gets from `rename`. As in OpenSearch, the backing index of a restored stream keeps its `.ds-`, so
/// the stream is renamed.
fn renamed(name: &str, of_stream: bool, (regex, replacement): &(Regex, String)) -> String {
    let (prefix, name) = match name.strip_prefix(data_stream::PREFIX) {
        Some(rest) if of_stream => (data_stream::PREFIX, rest),
        _ => ("", name),
    };
    let renamed = regex.replace_all(name, replacement.as_str());
    format!("{prefix}{renamed}")
}

/// The create body of a snapshot index without the aliases of its data stream, which [`adopt_streams`] gives back once
/// all backing indices are there.
pub(crate) fn own_body(stored: &layout::Index) -> Value {
    let mut body = stored.body.clone();
    if let (Some(backing), Some(aliases)) = (&stored.data_stream, body["aliases"].as_object_mut()) {
        aliases.retain(|name, _| !backing.aliases.contains_key(name));
    }
    body
}

/// A snapshot index's create body with the request's `index_settings` over it, `ignore_index_settings` removed,
/// and its aliases only with `include_aliases`.
fn index_body(stored: &layout::Index, request: &Value, include_aliases: bool) -> Value {
    let mut body = own_body(stored);
    if !include_aliases {
        body["aliases"] = json!({});
    }
    if let Some(settings) = body["settings"]["index"].as_object_mut() {
        for key in ignored(&request["ignore_index_settings"]) {
            settings.remove(key.trim_start_matches("index."));
        }
        if let Some(overrides) = request["index_settings"].as_object() {
            for (key, value) in overrides {
                let key = key.trim_start_matches("index.");
                if let Some(nested) = value.as_object().filter(|_| key == "index") {
                    settings.extend(nested.clone());
                } else {
                    settings.insert(key.to_owned(), value.clone());
                }
            }
        }
    }
    body
}

fn ignored(value: &Value) -> Vec<&str> {
    match value {
        Value::String(list) => list.split(',').collect(),
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// Creates `name` from `body`, and the matching index template: through the manager in a cluster, here otherwise.
pub(crate) fn create(engine: &Engine, name: &str, body: &Value) -> Result<(), IndexError> {
    let bytes = body.to_string().into_bytes();
    match engine.peers() {
        Some(peers) => by_manager(&*peers, name, bytes, false),
        None => crate::indices::create_index(engine, name, &bytes),
    }
}

/// [`create`] for an index that exists elsewhere already, which no template adds to.
pub(crate) fn create_as_is(engine: &Engine, name: &str, body: &Value) -> Result<(), IndexError> {
    let bytes = body.to_string().into_bytes();
    match engine.peers() {
        Some(peers) => by_manager(&*peers, name, bytes, true),
        None => crate::indices::create_as_is(engine, name, &bytes),
    }
}

fn by_manager(peers: &dyn Peers, name: &str, body: Vec<u8>, as_is: bool) -> Result<(), IndexError> {
    peers
        .create_index(name, body, as_is)
        .map_err(|reason| IndexError::of(ErrorKind::IoException, reason))
}

/// Writes a shard's documents into `index`, a batch at a time.
fn write(
    engine: &Engine,
    index: &str,
    records: Vec<edgewit_core::wal::Record>,
) -> Result<(), IndexError> {
    let mut operations: Vec<Operation> = records
        .into_iter()
        .filter_map(|record| {
            Some(Operation {
                action: Action::Index,
                index: index.to_owned(),
                id: Some(record.id),
                payload: Payload::Source(record.source?),
                pipeline: None,
                if_match: IfMatch::default(),
                routing: record.routing,
            })
        })
        .collect();
    let peers = engine.peers();
    while !operations.is_empty() {
        let rest = operations.split_off(operations.len().min(BATCH));
        let batch = std::mem::replace(&mut operations, rest);
        for applied in crate::reindex::write(engine, peers.as_deref(), batch, true, None)? {
            if let Applied::Failed(failure) = applied {
                return Err(IndexError::of(
                    ErrorKind::IoException,
                    format!(
                        "restoring [{}] into [{index}] failed: {}",
                        failure.id, failure.reason
                    ),
                ));
            }
        }
    }
    Ok(())
}

pub(crate) mod last;
mod searchable;
mod whole;
