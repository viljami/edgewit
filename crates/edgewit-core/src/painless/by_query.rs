//! The scripts of `_update_by_query` and `_reindex`: what one makes of a document that the query found.

use edgewit_painless::value::{Value, equal, show};
use serde_json::{Map, Value as Json};

use super::{Ctx, Definition, failed, node};
use crate::error::{ErrorKind, IndexError};

/// A document that a query found.
pub struct Hit<'a> {
    pub index: &'a str,
    pub id: &'a str,
    pub routing: Option<&'a str>,
    /// Its version, when the request reads it.
    pub version: Option<u64>,
    pub source: &'a str,
}

/// What a script wants done with a document.
pub enum Changed {
    Nothing,
    Deleted,
    /// The document, or nothing if the script took it away.
    Written(Option<Map<String, Json>>),
}

/// What a script changed besides the document: nothing for what stayed as it was, `Some(None)` for what it cleared.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Moved {
    pub index: Option<Option<String>>,
    pub id: Option<Option<String>>,
    pub routing: Option<Option<String>>,
    pub version: Option<Option<i64>>,
}

/// The names that `ctx` has.
const KNOWN: [&str; 6] = ["_index", "_id", "_version", "_routing", "_source", "op"];

/// Runs `script` on `hit`.
///
/// # Errors
///
/// Those of the script, and of what it left in `ctx` when that is not what OpenSearch takes.
pub fn change(script: &Definition, hit: &Hit<'_>) -> Result<(Changed, Moved), IndexError> {
    let version = hit.version.and_then(|version| i64::try_from(version).ok());
    let before = [
        ("_index", Value::text(hit.index)),
        ("_id", Value::text(hit.id)),
        ("_version", Value::Long(version.unwrap_or(-1))),
        ("_routing", hit.routing.map_or(Value::Null, Value::text)),
    ];
    let ctx = Ctx::new("index", &node(hit.source)?, before.to_vec());
    ctx.run(script)?;
    let op = match ctx.get("op") {
        None | Some(Value::Null) => {
            let why = "Script cleared operation type";
            return Err(IndexError::illegal_argument(why));
        }
        Some(_) => ctx.op()?,
    };
    let source = ctx.source()?;
    let changed = |at: usize| {
        let (name, was) = &before[at];
        let now = ctx.get(name).unwrap_or(Value::Null);
        (!equal(was, &now)).then_some(now)
    };
    let text = |now: Value| (!now.is_null()).then(|| show(&now));
    let moved = Moved {
        index: changed(0).map(text),
        id: changed(1).map(text),
        version: changed(2).map(|now| whole(&now)).transpose()?,
        routing: changed(3).map(text),
    };
    let changed = match op.to_lowercase().as_str() {
        "noop" => Changed::Nothing,
        "delete" => Changed::Deleted,
        "index" => {
            let added: Vec<String> = ctx.names();
            let added = added
                .into_iter()
                .filter(|name| !KNOWN.contains(&name.as_str()));
            let added: Vec<String> = added.collect();
            if !added.is_empty() {
                let why = format!("Invalid fields added to context [{}]", added.join(","));
                return Err(IndexError::illegal_argument(why));
            }
            Changed::Written(source)
        }
        _ => {
            let why = format!(
                "Operation type [{op}] not allowed, only [noop, index, delete] are allowed"
            );
            return Err(IndexError::illegal_argument(why));
        }
    };
    Ok((changed, moved))
}

/// The version that a script left.
fn whole(now: &Value) -> Result<Option<i64>, IndexError> {
    let refused = |shown: String| {
        let why = format!("_version may only be set to an int or a long but was [{shown}]");
        IndexError::illegal_argument(why)
    };
    Ok(Some(match now {
        Value::Null => return Ok(None),
        Value::Byte(number) => (*number).into(),
        Value::Short(number) => (*number).into(),
        Value::Int(number) => (*number).into(),
        Value::Long(number) => *number,
        Value::Float(_) | Value::Double(_) => {
            let shown = show(now);
            let whole = shown
                .strip_suffix(".0")
                .and_then(|whole| whole.parse().ok());
            whole.ok_or_else(|| refused(shown))?
        }
        _ => {
            let cause = failed::wrong_class(now, "java.lang.Number");
            return Err(refused(show(now)).with_caused_by(cause));
        }
    }))
}

impl Moved {
    /// Refuses every change, as `_update_by_query` does.
    ///
    /// # Errors
    ///
    /// 400 for the first of them.
    pub fn nowhere(&self) -> Result<(), IndexError> {
        let moved = [
            ("_index", self.index.is_some()),
            ("_id", self.id.is_some()),
            ("_version", self.version.is_some()),
            ("_routing", self.routing.is_some()),
        ];
        let moved = moved.iter().find(|(_, is_moved)| *is_moved);
        moved.map_or(Ok(()), |(name, _)| {
            Err(IndexError::illegal_argument(format!(
                "Modifying [{name}] not allowed"
            )))
        })
    }

    /// The index that the document goes to, `dest` unless the script names another.
    ///
    /// # Errors
    ///
    /// 500 when the script cleared it, as in OpenSearch.
    pub fn index(&self, dest: String) -> Result<String, IndexError> {
        match &self.index {
            None => Ok(dest),
            Some(Some(index)) => Ok(index.clone()),
            Some(None) => Err(IndexError::of(
                ErrorKind::NullPointerException,
                "Can't reindex without a destination index!",
            )),
        }
    }
}
