//! What `rest` asks of the cluster's health (ADR 0485).

use crate::{mapping::FieldType, sql::rows::Column};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rest {
    /// Whether the node answers by itself, without asking the cluster manager.
    pub is_local: bool,
    /// The most rows; there is one.
    pub most: Option<u64>,
}

impl Rest {
    /// The column of the answer.
    #[must_use]
    pub fn column() -> Column {
        Column::plain("response", FieldType::Keyword)
    }
}
