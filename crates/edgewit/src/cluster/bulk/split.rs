//! The operations of a `_bulk` body, read whole before any is sent to a node.

use axum::body::Bytes;
use edgewit_core::{
    bulk::{self, Action, Parser},
    error::IndexError,
};
use serde_json::{Map, Value};

use super::{Operation, Target, shard_of};
use crate::{
    auto_create::wanted, bulk::ended, cluster::route::Context, documents::if_match,
    error::OpenSearchError,
};

/// The operations of `body` with their shards.
///
/// # Errors
///
/// The single node's error for a body that it refuses.
pub(super) fn split(
    context: &Context,
    body: &Bytes,
    mut parser: Parser,
) -> Result<Vec<Operation>, OpenSearchError> {
    let mut lines = body.split(|byte| *byte == b'\n');
    // What follows the last newline.
    let rest = lines.next_back().unwrap_or_default();
    let mut operations = Vec::new();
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
        operations.push(place(context, operation, action, body.slice_ref(source))?);
    }
    ended(body.is_empty(), !rest.is_empty(), operations.is_empty())?;
    Ok(operations)
}

/// `operation`, read from the line `action`, with its shard. The line gets the index and id it leaves out.
fn place(
    context: &Context,
    operation: bulk::Operation,
    action: &[u8],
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
    let id = if let Some(id) = id {
        id
    } else {
        // A generated id has no version to compare with.
        for condition in if_match::PARAMS {
            meta.remove(*condition);
        }
        edgewit_core::id::document().map_err(IndexError::from)?
    };
    meta.insert("_index".to_owned(), index.clone().into());
    meta.insert("_id".to_owned(), id.clone().into());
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
    })
}
