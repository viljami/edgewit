//! The operations of a `_bulk` body, read whole before any is sent to a node.

use std::{collections::BTreeSet, time::Duration};

use axum::body::Bytes;
use edgewit_core::{
    bulk::{self, Action, Parser},
    error::IndexError,
};
use serde_json::{Map, Value};

use super::{Operation, Target, shard_of};
use crate::{
    auto_create::wanted,
    bulk::ended,
    cluster::{
        ingest::{Pipelines, Ran, Spent},
        route::Context,
    },
    documents::if_match,
    error::OpenSearchError,
    ingest::apply::ROOM,
};

/// The operations of a body, and how long their pipelines took when any ran.
pub(super) struct Split {
    pub operations: Vec<Operation>,
    /// The places in the body of those whose document was split.
    pub several: BTreeSet<usize>,
    pub ingest_took: Option<Duration>,
}

/// The operations of `body` with their shards, after their pipelines when `pipelines` runs them here.
///
/// # Errors
///
/// The single node's error for a body that it refuses.
pub(super) fn split(
    context: &Context,
    body: &Bytes,
    mut parser: Parser,
    pipelines: Option<&Pipelines>,
) -> Result<Split, OpenSearchError> {
    let mut lines = body.split(|byte| *byte == b'\n');
    // What follows the last newline.
    let rest = lines.next_back().unwrap_or_default();
    let mut operations = Vec::new();
    let mut spent = Spent {
        took: None,
        room: ROOM,
    };
    let (mut position, mut several) = (0, BTreeSet::new());
    let mut action: &[u8] = &[];
    for line in lines {
        let waited = parser.is_waiting();
        let Some(operation) = parser.line(&String::from_utf8_lossy(line))? else {
            action = line;
            continue;
        };
        let (action, source) = if waited {
            (action, line)
        } else {
            (line, &[][..])
        };
        // An empty source is a line too: without it, the next action would be read as this one's source.
        let source = if waited && source.is_empty() {
            Bytes::from_static(b"\n")
        } else {
            body.slice_ref(source)
        };
        // A generated id has no version to compare with.
        let named = operation.id.is_some();
        let ran = match pipelines {
            Some(pipelines) => pipelines.run(context, operation, &mut spent),
            None => Ran::Write(Box::new(operation), None),
        };
        let place = |part, source| place(context, part, (action, named), source);
        let placed = match ran {
            Ran::Write(operation, changed) => {
                vec![place(*operation, changed.map_or(source, Bytes::from))?]
            }
            Ran::Ended(item) => vec![Operation::ended(item)],
            Ran::Split(parts) => {
                several.insert(position);
                let parts = parts.into_iter().map(|part| match part {
                    Ok((part, source)) => place(part, source.into()),
                    Err(item) => Ok(Operation::ended(item)),
                });
                parts.collect::<Result<_, _>>()?
            }
        };
        operations.extend(
            placed
                .into_iter()
                .map(|placed| Operation { position, ..placed }),
        );
        position += 1;
    }
    ended(body.is_empty(), !rest.is_empty(), operations.is_empty())?;
    Ok(Split {
        operations,
        several,
        ingest_took: spent.took,
    })
}

/// `operation`, read from the line `action`, with its shard. The line gets the index, id and routing that the operation
/// has by now; `named` says whether it had an id of its own.
fn place(
    context: &Context,
    operation: bulk::Operation,
    (action, named): (&[u8], bool),
    source: Bytes,
) -> Result<Operation, OpenSearchError> {
    let bulk::Operation {
        action: kind,
        index,
        id,
        routing,
        ..
    } = operation;
    let mut line: Map<String, Value> =
        serde_json::from_slice(action).map_err(|err| IndexError::parse(err.to_string()))?;
    let mut meta = match line.remove(kind.as_str()) {
        Some(Value::Object(meta)) => meta,
        _ => Map::new(),
    };
    if !named {
        for condition in if_match::PARAMS {
            meta.remove(*condition);
        }
    }
    let id = match id {
        Some(id) => id,
        None => edgewit_core::id::document().map_err(IndexError::from)?,
    };
    meta.insert("_index".to_owned(), index.clone().into());
    meta.insert("_id".to_owned(), id.clone().into());
    match &routing {
        Some(routing) => meta.insert("routing".to_owned(), routing.clone().into()),
        None => meta.remove("routing"),
    };
    let line = Map::from_iter([(kind.as_str().to_owned(), Value::Object(meta))]);
    let target = Target {
        name: index,
        id,
        routing,
    };
    let shard = shard_of(&context.engine, &target);
    let creates = (kind != Action::Delete && shard.is_none())
        .then(|| target.name.clone())
        .filter(|index| wanted(&context.engine, &context.node.settings, index));
    Ok(Operation {
        lines: [Value::Object(line).to_string().into(), source],
        target,
        shard,
        creates,
        ended: None,
        position: 0,
    })
}
