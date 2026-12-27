//! The words of a `text` field, and the ids of the documents, as a column (ADR 0209), for the sorts and aggregations
//! that `fielddata: true` allows:
//! OpenSearch's fielddata, built from the postings the first time a segment is asked for it, and kept while it is used.

use tantivy::{
    DocId, DocSet, SegmentReader, TERMINATED, Term,
    columnar::{ColumnarReader, ColumnarWriter, DynamicColumn, StrColumn},
    schema::IndexRecordOption,
};

use super::kept::Kept;
use crate::{breaker, fields::ID, stop::Pace, store::TEXT};

/// What a word of a document takes while a column is built: its place here, and in the writer of the column.
const PLACE: usize = 2 * size_of::<(DocId, usize)>();

/// The words of each document at `path`, or its id at `_id`, in the segment `reader`, or `None` when it has none there. The memory counts
/// towards that of the search, and that of a column that is kept towards that of the node.
///
/// # Errors
///
/// When the segment's postings cannot be read.
pub fn column(reader: &SegmentReader, path: &str) -> tantivy::Result<Option<StrColumn>> {
    static KEPT: Kept<StrColumn> = Kept::new(4);
    if let Some(found) = KEPT.get(reader, path) {
        return Ok(Some(found));
    }
    let Read { words, held, whole } = read(reader, path)?;
    if held.is_empty() {
        return Ok(None);
    }
    let bytes = build(&words, &held, reader.max_doc())?;
    let size = bytes.len();
    breaker::grew(size);
    let column = open(bytes)?;
    if whole && let Some(column) = &column {
        KEPT.keep(reader, path, column.clone(), size);
    }
    Ok(column)
}

/// The words at a path, and which document holds which of them, in the order of the documents.
struct Read {
    words: Vec<String>,
    held: Vec<(DocId, usize)>,
    /// Whether all were read before the search ran out of time or memory.
    whole: bool,
}

fn read(reader: &SegmentReader, path: &str) -> tantivy::Result<Read> {
    let mut found = Read {
        words: Vec::new(),
        held: Vec::new(),
        whole: true,
    };
    let is_id = path == ID;
    let Ok(field) = reader.schema().get_field(if is_id { ID } else { TEXT }) else {
        return Ok(found);
    };
    let base = if is_id {
        Term::from_field_text(field, "")
    } else {
        let mut base = Term::from_field_json_path(field, path, true);
        base.append_type_and_str("");
        base
    };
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
            breaker::grew(PLACE);
            if breaker::tripped() {
                break;
            }
            doc = postings.advance();
        }
        breaker::grew(size_of::<String>() + word.len());
        found.words.push(String::from_utf8_lossy(word).into_owned());
        if pace.late() || breaker::tripped() {
            found.whole = false;
            break;
        }
    }
    found.held.sort_unstable();
    Ok(found)
}

/// The name of the only column in the bytes of one.
const NAME: &str = "words";

fn build(words: &[String], held: &[(DocId, usize)], documents: DocId) -> tantivy::Result<Vec<u8>> {
    let mut writer = ColumnarWriter::default();
    for (doc, word) in held {
        writer.record_str(*doc, NAME, &words[*word]);
    }
    let mut bytes = Vec::new();
    writer.serialize(documents, None, &mut bytes)?;
    Ok(bytes)
}

fn open(bytes: Vec<u8>) -> tantivy::Result<Option<StrColumn>> {
    for handle in ColumnarReader::open(bytes)?.read_columns(NAME)? {
        if let DynamicColumn::Str(column) = handle.open()? {
            return Ok(Some(column));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
