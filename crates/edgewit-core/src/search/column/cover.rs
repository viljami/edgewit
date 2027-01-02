//! The texts of a field that a user's roles mask (ADR 0247): read masked, so that whatever counts, orders or shows them
//! never has the real ones. The ordinals of a column are in the order of the real texts, which would tell about them.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use tantivy::{
    DocId, Score, SegmentReader, TantivyError,
    query::{EmptyScorer, EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{Columns, Keywords, Ords, Test, scan, text_of};
use crate::{restrict::Masked, stop::Pace};

/// So many texts are kept masked for the documents that come after. A hash takes about as long as reading a text.
const KEPT: usize = 1 << 16;

/// What masks the texts of a column.
pub(super) struct Cover {
    masks: Masked,
    path: String,
    /// The masked texts so far, by their ordinals.
    known: RefCell<HashMap<u64, String>>,
}

impl Cover {
    /// The masked text of the ordinal `ord` of `column`.
    pub(super) fn text(&self, column: &Keywords, ord: u64) -> Option<String> {
        let mut known = self.known.borrow_mut();
        if let Some(text) = known.get(&ord) {
            return Some(text.clone());
        }
        let text = self.masks.0.mask(&self.path, &text_of(column, ord)?)?;
        if known.len() < KEPT {
            known.insert(ord, text.clone());
        }
        Some(text)
    }
}

impl Columns {
    /// These columns, of the field at `path`, with their texts masked when `masks` has that field.
    #[must_use]
    pub fn masked(mut self, masks: Option<&Masked>, path: &str) -> Self {
        let masks = masks.filter(|masks| masks.0.masks(path));
        self.cover = masks.map(|masks| {
            Box::new(Cover {
                masks: masks.clone(),
                path: path.to_owned(),
                known: RefCell::default(),
            })
        });
        self
    }
}

/// Documents with a text at `path` whose mask is `text`; every match scores 1.
#[derive(Debug, Clone)]
pub struct Showing {
    pub path: String,
    pub text: String,
    pub masks: Masked,
}

impl Query for Showing {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for Showing {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let columns = Columns::open(reader, &self.path)?;
        let Some(column) = columns.only_text() else {
            return Ok(Box::new(EmptyScorer));
        };
        let mut ords = Ords::default();
        let mut pace = Pace::default();
        let mut texts = column.dictionary().stream()?;
        while !pace.late() && texts.advance() {
            let text = String::from_utf8_lossy(texts.key());
            if self.masks.0.mask(&self.path, &text).as_ref() == Some(&self.text) {
                ords.insert(texts.term_ord());
            }
        }
        let test = Test::Ords(Arc::new(ords));
        Ok(scan(columns, test, reader.max_doc(), boost))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        if self.scorer(reader, 1.0)?.seek(doc) != doc {
            let reason = format!("document {doc} does not match");
            return Err(TantivyError::InvalidArgument(reason));
        }
        Ok(Explanation::new("a text of the column shows as this", 1.0))
    }
}
