//! The documents that objects are read from.

use std::sync::Arc;

use serde_json::Value;
use tantivy::{DocAddress, TantivyDocument, schema::Value as _};

use crate::{error::IndexError, fields::Conflicts, search::compile::Context};

/// A document that objects are read from.
pub struct Whole {
    pub at: DocAddress,
    pub id: String,
    pub seq_no: Option<u64>,
    pub version: Option<u64>,
    /// The fields it ignored.
    pub conflicts: Conflicts,
}

impl Whole {
    /// Whether it ignored no field.
    pub fn is_whole(&self) -> bool {
        self.conflicts.is_empty()
    }
}

/// The document at `address`, and its `_source`.
///
/// # Errors
///
/// Any failure to read it.
pub fn document(ctx: &Context<'_>, address: DocAddress) -> Result<(Arc<Whole>, Value), IndexError> {
    let doc: TantivyDocument = ctx
        .searcher
        .doc(address)
        .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
    let id = doc.get_first(ctx.schema.id);
    let seq_no = doc.get_first(ctx.schema.seq_no);
    let source = doc.get_first(ctx.schema.source);
    let source: Value = source
        .and_then(|source| source.as_bytes())
        .and_then(|source| serde_json::from_slice(source).ok())
        .unwrap_or_default();
    let version = ctx.searcher.schema().get_field("_version");
    let version = version.ok().and_then(|field| doc.get_first(field));
    let whole = Whole {
        at: address,
        id: id.and_then(|id| id.as_str()).unwrap_or_default().to_owned(),
        seq_no: seq_no.and_then(|seq_no| seq_no.as_u64()),
        version: version.and_then(|version| version.as_u64()),
        conflicts: source
            .as_object()
            .map(|document| Conflicts::of(ctx.mappings, document))
            .unwrap_or_default(),
    };
    Ok((Arc::new(whole), source))
}
