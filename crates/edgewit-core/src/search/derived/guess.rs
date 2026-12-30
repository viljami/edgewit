//! The objects that a derived field of the type `object` gives, and the types of their values that the field does not say.

use serde_json::{Map, Value};
use tantivy::SegmentReader;

use super::OnShard;
use crate::{
    error::{ErrorKind, IndexError},
    mapping::{Dynamic, FieldType, Mappings, derived::type_named},
    painless::left,
    search::compile::Context,
};

/// How many documents of a shard are looked at.
const SAMPLED: u32 = 150;

/// The object in `text`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for anything else.
pub(super) fn object(text: &str) -> Result<Map<String, Value>, IndexError> {
    serde_json::from_str(text).map_err(|why| {
        IndexError::parse("Failed to parse content to map").with_caused_by(IndexError::of(
            ErrorKind::JsonParseException,
            why.to_string(),
        ))
    })
}

/// What `object` has at `path`.
pub(super) fn at<'a>(object: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    match path.split_once('.') {
        None => object.get(path),
        Some((first, rest)) => at(object.get(first)?.as_object()?, rest),
    }
}

/// The type of the field `on`, which is in objects, by the first value that a sample of the documents has: that which a new
/// field of a document gets.
///
/// # Errors
///
/// Those of the script.
pub(super) fn kind(ctx: &Context<'_>, on: &OnShard) -> Result<Option<FieldType>, IndexError> {
    let segments = ctx.searcher.segment_readers();
    let all: u32 = segments.iter().map(SegmentReader::max_doc).sum();
    let step = (all / SAMPLED).max(1);
    let mut start = 0;
    for reader in segments {
        let documents = on.on(reader);
        let own = (0..reader.max_doc()).filter(|doc| (start + doc).is_multiple_of(step));
        for doc in own {
            if reader
                .alive_bitset()
                .is_some_and(|alive| alive.is_deleted(doc))
            {
                continue;
            }
            let values = documents.values(doc, false)?;
            if let Some(first) = values.first().filter(|first| !first.is_null()) {
                return of_value(ctx.mappings, left(first)?);
            }
        }
        start += reader.max_doc();
    }
    Ok(None)
}

fn of_value(mappings: &Mappings, value: Value) -> Result<Option<FieldType>, IndexError> {
    const NAME: &str = "field";
    let empty = Mappings {
        dynamic: Dynamic::True,
        detection: mappings.detection.clone(),
        ..Mappings::default()
    };
    let document = Map::from_iter([(NAME.to_owned(), value)]);
    let Some(added) = empty.dynamic_fields(&document)? else {
        return Ok(None);
    };
    let field = added.properties.get(NAME);
    field
        .map(|field| type_named(field.main().name()))
        .transpose()
}
