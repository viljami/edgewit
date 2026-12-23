//! The `_bulk` requests a page of changes becomes, and what their answers mean (ADR 0129).

use edgewit_core::{bulk::source_line, changes::Change, wal::Op};
use serde_json::{Value, json};

use super::store::{Failure, State};

/// The most bytes in one `_bulk`, unless a single document has more.
const MAX_BYTES: usize = 10 << 20;

/// The bits of a version that hold the `_seq_no`; the primary term is above them.
const SEQ_NO_BITS: u32 = 40;

/// The external version of the change `seq_no` of a shard in primary term `term`: greater for every later write of a
/// document, also after a failover, whose new primary may give a `_seq_no` again.
#[must_use]
pub fn version(term: u64, seq_no: u64) -> u64 {
    (term.saturating_sub(1) << SEQ_NO_BITS) | seq_no
}

/// One `_bulk` body and how many operations it has.
#[derive(Debug, PartialEq, Eq)]
pub struct Batch {
    pub body: String,
    pub operations: usize,
}

/// The `changes` as `_bulk` bodies for `target_index`, in order, each of at most `size` operations. `terms` holds each
/// shard's primary term.
#[must_use]
pub fn batches(changes: &[Change], terms: &[u64], target_index: &str, size: usize) -> Vec<Batch> {
    let mut batches: Vec<Batch> = Vec::new();
    for change in changes {
        let record = &change.record;
        let term = terms.get(change.shard as usize).copied().unwrap_or(1);
        let mut metadata = json!({
            "_index": target_index,
            "_id": record.id,
            "version": version(term, record.seq_no),
            "version_type": "external_gte",
        });
        if let Some(routing) = &record.routing {
            metadata["routing"] = routing.as_str().into();
        }
        let source = record.source.as_deref().filter(|_| record.op == Op::Index);
        let action = if source.is_some() { "index" } else { "delete" };
        let mut lines = format!("{}\n", json!({action: metadata}));
        if let Some(source) = source {
            lines.push_str(&source_line(source));
        }
        match batches.last_mut() {
            Some(batch)
                if batch.operations < size && batch.body.len() + lines.len() <= MAX_BYTES =>
            {
                batch.body.push_str(&lines);
                batch.operations += 1;
            }
            _ => batches.push(Batch {
                body: lines,
                operations: 1,
            }),
        }
    }
    batches
}

/// What a `_bulk` answer means.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The target has every operation, but for the documents it refuses for good: how many, and the first one.
    Taken {
        refused: u64,
        first: Option<Failure>,
    },
    /// The same request may work later.
    Later(Failure),
}

/// Reads the `items` of a successful `_bulk` answer to `operations` operations. A 400 or a 409 is the document's fault
/// and stays; anything else, such as a missing index or permission, is the target's and may pass.
#[must_use]
pub fn judge(answer: &Value, operations: usize) -> Verdict {
    let items = answer["items"].as_array().map_or(&[][..], Vec::as_slice);
    if items.len() != operations {
        return Verdict::Later(retry(
            "unexpected_answer",
            format!(
                "the target answered {} items for {operations} operations",
                items.len()
            ),
        ));
    }
    let mut refused = 0;
    let mut first = None;
    for item in items {
        let result = item.as_object().and_then(|item| item.values().next());
        // Deleting a document the target never had answers 404 without an error.
        let Some(result) = result.filter(|result| result["error"].is_object()) else {
            continue;
        };
        let permanent = matches!(result["status"].as_u64(), Some(400 | 409));
        let failure = failure(
            &result["error"],
            if permanent {
                State::Stopped
            } else {
                State::Retrying
            },
            result["_id"].as_str(),
        );
        if !permanent {
            return Verdict::Later(failure);
        }
        refused += 1;
        first.get_or_insert(failure);
    }
    Verdict::Taken { refused, first }
}

/// The failure that OpenSearch's `error` object describes, its root cause's reason added.
fn failure(error: &Value, state: State, id: Option<&str>) -> Failure {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let mut reason = text(&error["reason"]);
    if let Some(cause) = error["caused_by"]["reason"].as_str() {
        reason = format!("{reason}: {cause}");
    }
    Failure {
        state,
        kind: text(&error["type"]),
        reason,
        id: id.map(str::to_owned),
    }
}

/// A failure to try again after.
#[must_use]
pub fn retry(kind: &str, reason: impl Into<String>) -> Failure {
    Failure {
        state: State::Retrying,
        kind: kind.to_owned(),
        reason: reason.into(),
        id: None,
    }
}

/// The failure of a whole request that the target answered with `status` and `body`.
#[must_use]
pub fn refused_whole(status: u16, body: &[u8]) -> Failure {
    match serde_json::from_slice::<Value>(body) {
        Ok(answer) if answer["error"].is_object() => {
            failure(&answer["error"], State::Retrying, None)
        }
        _ => retry("http_error", format!("the target answered HTTP {status}")),
    }
}

#[cfg(test)]
mod tests;
