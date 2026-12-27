//! Fields that a saved query names and the index does not have, which `index.percolator.map_unmapped_fields_as_text` lets
//! it take for `text` (ADR 0291).

use std::sync::Arc;

use super::{FieldType, Mappings, TextField};

/// What mappings do with a field that they do not have.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unmapped {
    /// Whether saved queries may take it for `text`, which the index's settings keep.
    pub is_text: bool,
    /// What such a query takes it for, in [`Mappings::for_saved`].
    pub(super) field: Option<Arc<FieldType>>,
}

impl Mappings {
    /// What saved queries read when they may name fields that the index does not have: these mappings, with `text` for
    /// every other field.
    #[must_use]
    pub fn for_saved(&self) -> Option<Self> {
        if !self.unmapped.is_text {
            return None;
        }
        let mut text = TextField::default();
        text.bind(&self.analyzers).ok()?;
        let mut mappings = self.clone();
        mappings.unmapped.field = Some(Arc::new(FieldType::Text(text)));
        Some(mappings)
    }

    /// What a query takes a field for that the mappings do not have.
    pub(crate) fn unmapped_field(&self) -> Option<&FieldType> {
        self.unmapped.field.as_deref()
    }
}
