//! The writes of a stream (ADR 0490): all on the shard that reads them, whatever their ids are, as in OpenSearch.

use std::{cell::Cell, rc::Rc, sync::Arc};

use super::{Operation, Payload, Target, decider, keep, map_dynamic};
use crate::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
    settings::Level,
    shard::{Write, Written},
};

/// Writes `operations`, which name their documents, to shard `number` of `meta`, in order. Returns what came of each. When
/// `stops`, nothing after the first that fails is written, and the answer ends with it. One that is late by its version, or
/// creates a document that is there, does not count as failed.
///
/// # Errors
///
/// The shard cannot be written to.
pub fn write(
    engine: &Engine,
    meta: IndexMeta,
    number: u32,
    operations: Vec<Operation>,
    stops: bool,
) -> Result<Vec<Result<Written, IndexError>>, IndexError> {
    meta.settings.allow(&meta.name, Level::Write)?;
    let mut target = Target::new(meta);
    let has_failed = Rc::new(Cell::new(false));
    let mut results = Vec::with_capacity(operations.len());
    let mut writes = Vec::with_capacity(operations.len());
    for mut operation in operations {
        let id = operation.id.clone().unwrap_or_default();
        let kept = keep(engine, &target.meta.name, &mut operation);
        if let Err(error) = kept.and_then(|()| map_dynamic(engine, &mut target, &id, &operation)) {
            results.push(Err(error));
            if stops {
                break;
            }
            continue;
        }
        let payload = std::mem::replace(&mut operation.payload, Payload::None);
        let meta = Arc::clone(&target.meta);
        let decide = decider(
            (Arc::clone(&meta), target.takes_all),
            (id.clone(), None),
            operation.action,
            payload,
            None,
        );
        let decide = operation.if_match.guard(&meta, &id, 0, decide);
        let has_failed = Rc::clone(&has_failed);
        writes.push((
            results.len(),
            Write::new(
                id,
                Box::new(move |current| {
                    if stops && has_failed.get() {
                        return Err(after_failure());
                    }
                    let change = decide(current);
                    has_failed.set(change.as_ref().is_err_and(|error| !is_late(error)));
                    change
                }),
            ),
        ));
        results.push(Err(after_failure()));
    }
    let shard = engine.shard_of(&target.meta, number)?;
    let (places, writes): (Vec<usize>, Vec<Write<'_>>) = writes.into_iter().unzip();
    for (place, result) in places.into_iter().zip(shard.write_all(writes)) {
        results[place] = result;
    }
    if stops
        && let Some(failed) = results
            .iter()
            .position(|result| result.as_ref().is_err_and(|error| !is_late(error)))
    {
        results.truncate(failed + 1);
    }
    Ok(results)
}

/// Whether a write was only refused because the document is as new.
#[must_use]
pub fn is_late(error: &IndexError) -> bool {
    error.kind == ErrorKind::VersionConflictEngineException
}

/// Stands for the result of a write that did not run.
fn after_failure() -> IndexError {
    IndexError::of(
        ErrorKind::IllegalStateException,
        "a message before this one failed",
    )
}

#[cfg(test)]
mod tests;
