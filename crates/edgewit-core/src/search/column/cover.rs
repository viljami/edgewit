//! The texts of a field that a user's roles mask (ADR 0247): read masked, so that whatever counts, orders or shows them
//! never has the real ones. The ordinals of a column are in the order of the real texts, which would tell about them.

use std::{cell::RefCell, collections::HashMap};

use tantivy::columnar::StrColumn;

use super::{Columns, text_of};
use crate::restrict::Masked;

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
    pub(super) fn text(&self, column: &StrColumn, ord: u64) -> Option<String> {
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
