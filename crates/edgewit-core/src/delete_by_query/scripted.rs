//! Updates by query with a script (ADR 0486).

use serde_json::Value;

use super::{Found, Left, Pipelines};
use crate::{
    error::IndexError,
    painless::{self, Changed, Definition, Hit},
    search::Target,
};

/// Runs `script` on each document of `batch`, found in `index`, and leaves in the batch those that are to be written or
/// deleted. Gives what is already known of each write.
///
/// # Errors
///
/// Those of the script, which end the whole request, as in OpenSearch.
pub(super) fn run(
    script: &Definition,
    index: &str,
    batch: &mut Vec<Found>,
) -> Result<Vec<Option<Left>>, IndexError> {
    let mut known = Vec::with_capacity(batch.len());
    let mut kept = Vec::with_capacity(batch.len());
    for mut found in batch.drain(..) {
        let hit = Hit {
            index,
            id: &found.id,
            routing: found.routing.as_deref(),
            version: None,
            source: &found.source,
        };
        let (changed, moved) = painless::change(script, &hit)?;
        moved.nowhere()?;
        known.push(match changed {
            Changed::Nothing => continue,
            Changed::Deleted => {
                found.is_deleted = true;
                None
            }
            Changed::Written(Some(source)) => {
                found.source = Value::Object(source).to_string();
                None
            }
            Changed::Written(None) => Some(Err(painless::nothing())),
        });
        kept.push(found);
    }
    *batch = kept;
    Ok(known)
}

/// Puts what `pipelines` leave of the documents of `batch` into `left`, for those that are written and not yet refused.
pub(super) fn through(
    pipelines: &dyn Pipelines,
    now: &mut Target,
    batch: &[Found],
    left: &mut [Option<Left>],
) {
    let open: Vec<usize> = (0..batch.len())
        .filter(|at| left[*at].is_none() && !batch[*at].is_deleted)
        .collect();
    let documents: Vec<Found> = open.iter().map(|at| batch[*at].clone()).collect();
    for (at, done) in open.into_iter().zip(pipelines.run(now, &documents)) {
        left[at] = Some(done);
    }
}
