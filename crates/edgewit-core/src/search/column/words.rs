//! The words of a `text` field as a column (ADR 0209), for the sorts and aggregations that `fielddata: true` allows:
//! OpenSearch's fielddata, built from the postings the first time a segment is asked for it, and kept while it is used.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use tantivy::{
    DocId, DocSet, SegmentReader, TERMINATED, Term,
    columnar::{ColumnarReader, ColumnarWriter, DynamicColumn, StrColumn},
    index::SegmentId,
    schema::IndexRecordOption,
};

use crate::{stop::Pace, store::TEXT};

/// How many columns are kept, over all segments and fields.
const KEPT: usize = 256;

/// The words of each document at `path` in the segment `reader`, or `None` when it has none there.
///
/// # Errors
///
/// When the segment's postings cannot be read.
pub fn column(reader: &SegmentReader, path: &str) -> tantivy::Result<Option<StrColumn>> {
    static CACHE: Mutex<BTreeMap<(SegmentId, String), StrColumn>> = Mutex::new(BTreeMap::new());
    let key = (reader.segment_id(), path.to_owned());
    let cached = || CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = cached().get(&key) {
        return Ok(Some(found.clone()));
    }
    let Read { words, held, whole } = read(reader, path)?;
    if held.is_empty() {
        return Ok(None);
    }
    let Some(column) = build(&words, &held, reader.max_doc())? else {
        return Ok(None);
    };
    if whole {
        let mut cache = cached();
        // Merged-away segments leave entries behind: start over now and then rather than grow without end.
        if cache.len() >= KEPT {
            cache.clear();
        }
        cache.insert(key, column.clone());
    }
    Ok(Some(column))
}

/// The words at a path, and which document holds which of them, in the order of the documents.
struct Read {
    words: Vec<String>,
    held: Vec<(DocId, usize)>,
    /// Whether all were read before the search ran out of time.
    whole: bool,
}

fn read(reader: &SegmentReader, path: &str) -> tantivy::Result<Read> {
    let mut found = Read {
        words: Vec::new(),
        held: Vec::new(),
        whole: true,
    };
    let Ok(field) = reader.schema().get_field(TEXT) else {
        return Ok(found);
    };
    let mut base = Term::from_field_json_path(field, path, true);
    base.append_type_and_str("");
    let start = base.serialized_value_bytes();
    let index = reader.inverted_index(field)?;
    let mut stream = index.terms().range().ge(start).into_stream()?;
    let mut pace = Pace::default();
    while stream.advance() {
        let Some(word) = stream.key().strip_prefix(start) else {
            break;
        };
        let mut postings =
            index.read_postings_from_terminfo(stream.value(), IndexRecordOption::Basic)?;
        let mut doc = postings.doc();
        while doc != TERMINATED {
            found.held.push((doc, found.words.len()));
            doc = postings.advance();
        }
        found.words.push(String::from_utf8_lossy(word).into_owned());
        if pace.late() {
            found.whole = false;
            break;
        }
    }
    found.held.sort_unstable();
    Ok(found)
}

fn build(
    words: &[String],
    held: &[(DocId, usize)],
    documents: DocId,
) -> tantivy::Result<Option<StrColumn>> {
    const NAME: &str = "words";
    let mut writer = ColumnarWriter::default();
    for (doc, word) in held {
        writer.record_str(*doc, NAME, &words[*word]);
    }
    let mut bytes = Vec::new();
    writer.serialize(documents, None, &mut bytes)?;
    let columns = ColumnarReader::open(bytes)?.read_columns(NAME)?;
    for handle in columns {
        if let DynamicColumn::Str(column) = handle.open()? {
            return Ok(Some(column));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
