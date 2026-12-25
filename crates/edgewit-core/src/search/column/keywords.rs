//! The column of a path's keywords: the texts of a segment, each with a number in their order, and which of them each
//! document has. The objects of a `nested` field can take the place of the documents ([`super::objects`]).

use std::io;

use tantivy::{
    DocId,
    columnar::{Column, Dictionary, StrColumn},
};

/// The keywords of a path in a segment.
#[derive(Debug, Clone)]
pub struct Keywords {
    texts: StrColumn,
    pub(super) ords: Column<u64>,
}

impl From<StrColumn> for Keywords {
    fn from(texts: StrColumn) -> Self {
        let ords = texts.ords().clone();
        Self { texts, ords }
    }
}

impl Keywords {
    /// Every text, in order.
    #[must_use]
    pub fn dictionary(&self) -> &Dictionary {
        self.texts.dictionary()
    }

    #[must_use]
    pub fn num_terms(&self) -> usize {
        self.texts.num_terms()
    }

    /// The numbers of the texts that each document has.
    #[must_use]
    pub fn ords(&self) -> &Column<u64> {
        &self.ords
    }

    /// Those of `doc`.
    pub fn term_ords(&self, doc: DocId) -> impl Iterator<Item = u64> + '_ {
        self.ords.values_for_doc(doc)
    }

    /// Puts the text with the number `ord` in `text`. False, with nothing there, when there is none.
    ///
    /// # Errors
    ///
    /// Any failure to read it.
    pub fn ord_to_str(&self, ord: u64, text: &mut String) -> io::Result<bool> {
        self.texts.ord_to_str(ord, text)
    }
}
