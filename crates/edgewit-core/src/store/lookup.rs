//! Reading one committed document by its id.

use std::io;

use tantivy::{
    DocAddress, Searcher, TantivyDocument, collector::DocSetCollector, query::TermQuery,
    schema::IndexRecordOption,
};

use super::{Store, StoredDoc, ignored};

impl Store {
    /// The committed document `id`, if any.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn lookup(&self, id: &str) -> io::Result<Option<StoredDoc>> {
        let searcher = self.reader.searcher();
        self.find(&searcher, id)?
            .map(|address| self.read(&searcher, address))
            .transpose()
    }

    /// [`Store::lookup`], with the document's `_ignored`.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn lookup_shown(&self, id: &str) -> io::Result<Option<(StoredDoc, Vec<String>)>> {
        let searcher = self.reader.searcher();
        self.find(&searcher, id)?
            .map(|address| {
                let names = ignored::of(&searcher, address)?;
                Ok((self.read(&searcher, address)?, names))
            })
            .transpose()
    }

    fn find(&self, searcher: &Searcher, id: &str) -> io::Result<Option<DocAddress>> {
        let query = TermQuery::new(self.term(id), IndexRecordOption::Basic);
        let found = searcher
            .search(&query, &DocSetCollector)
            .map_err(io::Error::other)?;
        Ok(found.into_iter().next())
    }

    fn read(&self, searcher: &Searcher, address: DocAddress) -> io::Result<StoredDoc> {
        let doc: TantivyDocument = searcher.doc(address).map_err(io::Error::other)?;
        Ok(self.schema_fields().stored(&doc)?.1)
    }
}
