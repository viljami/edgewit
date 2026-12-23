//! `split_document`: a document with a list becomes one document for each element, with the document's other fields
//! (ADR 0184). Edgewit's own: in OpenSearch a pipeline gives one document for each it gets.

use serde_json::{Map, Value};

use super::{Env, Flow, Step};
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{config::Config, document::Document, java},
};

/// The `_ingest` field that says which element a document has, from 0.
const POSITION: &str = "_split";

#[derive(Debug)]
struct SplitDocument {
    field: String,
    target: String,
    add_to_root: bool,
    ignore_missing: bool,
}

/// Parses `split_document`: `field`, `target_field`, `add_to_root`, `ignore_missing`.
///
/// # Errors
///
/// A `parse_exception` for a missing field, or a target field with `add_to_root`.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let target = config.opt_string("target_field")?;
    let add_to_root = config.boolean("add_to_root", false)?;
    if add_to_root && target.is_some() {
        return Err(config.error(
            Some("target_field"),
            "[target_field] Cannot set a target field while also setting `add_to_root` to true",
        ));
    }
    Ok(Box::new(SplitDocument {
        target: target.unwrap_or_else(|| field.clone()),
        field,
        add_to_root,
        ignore_missing: config.boolean("ignore_missing", false)?,
    }))
}

impl Step for SplitDocument {
    fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some(value) = doc.get_present(&self.field, self.ignore_missing)? else {
            return Ok(Flow::Continue);
        };
        let Value::Array(items) = value.clone() else {
            return Err(IndexError::illegal_argument(format!(
                "field [{}] of type [{}] is not a list, so the document cannot be split by it",
                self.field,
                java::type_name(value)
            )));
        };
        let mut rest = doc.clone();
        rest.remove(&self.field)?;
        make_room(&rest, items.len(), env)?;
        let parts = items.into_iter().enumerate();
        let parts = parts.map(|(at, item)| self.part(rest.clone(), at, item));
        Ok(Flow::Split(parts.collect::<Result<_, _>>()?))
    }
}

impl SplitDocument {
    /// The document for `item`, the element at `at`, from the document without the list.
    fn part(&self, mut part: Document, at: usize, item: Value) -> Result<Document, IndexError> {
        if let Some(Value::String(id)) = part.ctx_mut().get_mut("_id") {
            *id = format!("{id}-{at}");
        }
        part.ingest_mut().insert(POSITION.to_owned(), at.into());
        if self.add_to_root {
            let Value::Object(fields) = item else {
                return Err(IndexError::illegal_argument(format!(
                    "element [{at}] of field [{}] is not an object, so its fields cannot be added to the root",
                    self.field
                )));
            };
            part.ctx_mut().extend(fields);
        } else {
            part.set(&self.target, item)?;
        }
        Ok(part)
    }
}

/// Takes the room for `count` copies of `rest`.
///
/// # Errors
///
/// A 400 when one document would become too many or too large ones; a 429 when it would fit in a request of its own.
fn make_room(rest: &Document, count: usize, env: &mut Env<'_>) -> Result<(), IndexError> {
    let room = &mut env.room;
    let bytes = size(rest.ctx()).saturating_mul(count);
    let all = super::Room::default();
    if count > room.documents || bytes > all.bytes {
        return Err(IndexError::illegal_argument(format!(
            "a document can be split into at most [{}] documents that take [{}] bytes",
            all.documents, all.bytes
        )));
    }
    if bytes > room.bytes {
        return Err(IndexError::of(
            ErrorKind::RejectedExecutionException,
            "the documents that this request is split into take too much memory; send fewer at a time",
        ));
    }
    room.documents -= count;
    room.bytes -= bytes;
    Ok(())
}

/// About how many bytes `fields` take.
fn size(fields: &Map<String, Value>) -> usize {
    let entry = |(name, value): (&String, &Value)| name.len() + size_of_value(value);
    fields.iter().map(entry).sum()
}

fn size_of_value(value: &Value) -> usize {
    32 + match value {
        Value::String(text) => text.len(),
        Value::Array(items) => items.iter().map(size_of_value).sum(),
        Value::Object(fields) => size(fields),
        _ => 0,
    }
}

#[cfg(test)]
mod tests;
