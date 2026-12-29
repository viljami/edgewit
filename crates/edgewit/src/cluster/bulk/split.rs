//! The operations of a `_bulk` body, read whole before any is sent to a node.

use std::{collections::BTreeSet, time::Duration};

use axum::body::Bytes;
use edgewit_core::{
    bulk::{self, Action, Parser, Payload},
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
    documents::{self, op_type},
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

/// How many operations have their pipelines run together, and how large they are: a model is asked for several documents
/// at once.
const GROUP: usize = 500;
const GROUP_BYTES: usize = 5 << 20;

/// An operation as its lines say it.
struct Read<'a> {
    operation: bulk::Operation,
    action: &'a [u8],
    /// Whether it has an id of its own.
    named: bool,
    source: Bytes,
}

/// A body on its way to a [`Split`].
struct Run<'a> {
    context: &'a Context,
    pipelines: Option<&'a Pipelines>,
    spent: Spent,
    operations: Vec<Operation>,
    several: BTreeSet<usize>,
    /// The place of the next operation in the body.
    position: usize,
}

impl Run<'_> {
    /// Adds the operations of `group`, after their pipelines.
    fn group(&mut self, group: Vec<Read<'_>>) -> Result<(), OpenSearchError> {
        let mut lines = Vec::with_capacity(group.len());
        let mut operations = Vec::with_capacity(group.len());
        for read in group {
            lines.push(((read.action, read.named), read.source));
            operations.push(read.operation);
        }
        let ran = match self.pipelines {
            Some(pipelines) => pipelines.run(self.context, operations, &mut self.spent),
            None => operations
                .into_iter()
                .map(|operation| Ran::Write(Box::new(operation), None))
                .collect(),
        };
        for (ran, (line, source)) in ran.into_iter().zip(lines) {
            let place = |part, source| place(self.context, part, line, source);
            let placed = match ran {
                Ran::Write(operation, changed) => {
                    vec![place(*operation, changed.map_or(source, Bytes::from))?]
                }
                Ran::Updated(operation) => {
                    let changed = match &operation.payload {
                        Payload::Update(request) => request.rewritten(&source),
                        _ => None,
                    };
                    vec![place(*operation, changed.map_or(source, Bytes::from))?]
                }
                Ran::Ended(item) => vec![Operation::ended(item)],
                Ran::Split(parts) => {
                    self.several.insert(self.position);
                    let parts = parts.into_iter().map(|part| match part {
                        Ok((part, source)) => place(part, source.into()),
                        Err(item) => Ok(Operation::ended(item)),
                    });
                    parts.collect::<Result<_, _>>()?
                }
            };
            let position = self.position;
            let placed = placed.into_iter();
            self.operations
                .extend(placed.map(|placed| Operation { position, ..placed }));
            self.position += 1;
        }
        Ok(())
    }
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
    let mut run = Run {
        context,
        pipelines,
        spent: Spent {
            took: None,
            room: ROOM,
        },
        operations: Vec::new(),
        several: BTreeSet::new(),
        position: 0,
    };
    let (mut group, mut bytes) = (Vec::new(), 0);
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
        bytes += source.len();
        group.push(Read {
            operation,
            action,
            named,
            source,
        });
        if group.len() == GROUP || bytes > GROUP_BYTES {
            run.group(std::mem::take(&mut group))?;
            bytes = 0;
        }
    }
    run.group(group)?;
    let Run {
        operations,
        several,
        spent,
        ..
    } = run;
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
        if_match,
        ..
    } = operation;
    let mut line: Map<String, Value> =
        serde_json::from_slice(action).map_err(|err| IndexError::parse(err.to_string()))?;
    // An `index` with the `op_type` `create` is one that creates.
    let mut meta = match std::mem::take(&mut line).into_iter().next() {
        Some((_, Value::Object(meta))) => meta,
        _ => Map::new(),
    };
    meta.remove(op_type::PARAM);
    if !named {
        for condition in documents::if_match::PARAMS {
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
    let creates = (kind != Action::Delete && shard.is_none() && !if_match.alias_only)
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
