//! What a store keeps of a document, read back from tantivy.

use std::io;

use tantivy::{TantivyDocument, schema::Value as _};

use super::{SchemaFields, StoredDoc};

impl SchemaFields {
    /// The id and the stored fields of `doc`.
    pub(crate) fn stored(&self, doc: &TantivyDocument) -> io::Result<(String, StoredDoc)> {
        let id = doc
            .get_first(self.id)
            .and_then(|value| value.as_str())
            .ok_or_else(|| io::Error::other("a document without an id in tantivy"))?
            .to_owned();
        let mut sources = doc
            .get_all(self.source)
            .filter_map(|value| value.as_bytes())
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        let source = sources.next();
        // A custom routing is kept as a second `_source` value (ADR 0097).
        let routing = sources.next();
        let version = doc.get_first(self.version).and_then(|value| value.as_u64());
        let seq_no = doc.get_first(self.seq_no).and_then(|value| value.as_u64());
        match (source, version, seq_no) {
            (Some(source), Some(version), Some(seq_no)) => Ok((
                id,
                StoredDoc {
                    source,
                    version,
                    seq_no,
                    routing,
                },
            )),
            _ => Err(io::Error::other("a document is incomplete in tantivy")),
        }
    }
}
