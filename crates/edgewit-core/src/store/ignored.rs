//! A document's `_ignored` (ADR 0162): the fields with values that did not fit them, as they were when it was indexed.

use std::io;

use tantivy::{DocAddress, Searcher};

use crate::{fields::IGNORED, java_hash, search::column::Columns, store::FIELDS};

/// The names in the `_ignored` of the document at `address`, in OpenSearch's order.
///
/// # Errors
///
/// Any tantivy failure.
pub fn of(searcher: &Searcher, address: DocAddress) -> io::Result<Vec<String>> {
    let reader = searcher.segment_reader(address.segment_ord);
    let columns = Columns::open_in(reader, FIELDS, IGNORED).map_err(io::Error::other)?;
    Ok(in_order(columns.texts(address.doc_id)))
}

/// `names` in the order of the Java `HashSet` OpenSearch keeps them in.
#[must_use]
pub fn in_order(mut names: Vec<String>) -> Vec<String> {
    java_hash::in_map_order(&mut names, |name| name);
    names
}
