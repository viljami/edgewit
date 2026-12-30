//! Updates by a script (ADR 0486).

use std::sync::{Arc, Mutex, PoisonError};

use edgewit_painless::{fault::HOLDS_ITSELF, value::Value};
use serde_json::{Map, Value as Json};

use crate::{
    error::IndexError,
    painless::{self, Ctx, Definition},
    search::now,
    store::StoredDoc,
};

/// What a script makes of a document.
pub(super) enum Changed {
    Document(Map<String, Json>),
    Deleted,
    Nothing,
}

/// What `script` makes of the document `current`, the one with `id` of `index`.
///
/// # Errors
///
/// 400 for a script that fails, and for what it leaves when that is no document.
pub(super) fn changed(
    script: &Definition,
    current: &StoredDoc,
    (index, id): (&str, &str),
) -> Result<Changed, IndexError> {
    let routing = current.routing.as_deref().map_or(Value::Null, Value::text);
    let version = i64::try_from(current.version).unwrap_or(i64::MAX);
    let known = vec![
        ("_index", Value::text(index)),
        ("_id", Value::text(id)),
        ("_version", Value::Long(version)),
        ("_routing", routing),
        ("_now", Value::Long(now())),
    ];
    let ctx = Ctx::new("index", &painless::node(&current.source)?, known);
    ran(&ctx, script)?;
    let (op, source) = (ctx.op()?, ctx.source()?);
    Ok(match op.as_str() {
        "index" => Changed::Document(source.ok_or_else(painless::nothing)?),
        "delete" => Changed::Deleted,
        _ => Changed::Nothing,
    })
}

/// The document that `script` makes of `upsert` when there is none yet, or nothing if it does not want one.
///
/// # Errors
///
/// As [`changed`].
pub(super) fn made(
    script: &Definition,
    upsert: &Map<String, Json>,
) -> Result<Option<Map<String, Json>>, IndexError> {
    let upsert = serde_json::to_string(upsert).map_err(std::io::Error::other)?;
    let ctx = Ctx::new(
        "create",
        &painless::node(&upsert)?,
        vec![("_now", Value::Long(now()))],
    );
    ran(&ctx, script)?;
    let (op, source) = (ctx.op()?, ctx.source()?);
    if op != "create" {
        return Ok(None);
    }
    source.ok_or_else(painless::nothing).map(Some)
}

fn ran(ctx: &Ctx, script: &Definition) -> Result<(), IndexError> {
    let failed = |why: IndexError| {
        if why.reason == HOLDS_ITSELF {
            return why;
        }
        IndexError::illegal_argument("failed to execute script").with_caused_by(why)
    };
    ctx.run(script).map_err(failed)
}

/// What a script made of a document. The mappings may need new fields before it can be written, or ingest pipelines may
/// have to run on it: the update is then tried again, but not the script, which could make something else.
#[derive(Debug, Clone, Default)]
pub struct Made(Arc<Mutex<Option<Kept>>>);

/// The `_seq_no` of the document that a script ran on, and what it made of it.
type Kept = (Option<u64>, Map<String, Json>);

impl Made {
    /// What the script made of the document with `seq_no`, if it ran on that one.
    pub(super) fn of(&self, seq_no: Option<u64>) -> Option<Map<String, Json>> {
        let made = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (of, document) = made.as_ref()?;
        (*of == seq_no).then(|| document.clone())
    }

    pub(super) fn keep(&self, seq_no: Option<u64>, document: &Map<String, Json>) {
        let mut made = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *made = Some((seq_no, document.clone()));
    }
}

/// Two requests are the same whatever came of them.
impl PartialEq for Made {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Made {}
