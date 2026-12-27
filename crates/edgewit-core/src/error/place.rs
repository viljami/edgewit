//! Where in the request body an error is.

use super::IndexError;
use crate::json_tree::Pos;

impl IndexError {
    /// The error, which came up when the reader was at `pos`.
    #[must_use]
    pub fn read_at(mut self, pos: Pos) -> Self {
        self.detail.get_or_insert_with(Box::default).reader = Some(pos);
        self
    }

    /// The error, which came up when the reader was at `pos` unless it says where.
    #[must_use]
    pub fn read_until(self, pos: Pos) -> Self {
        if self.place().is_some() {
            return self;
        }
        self.read_at(pos)
    }

    /// Where in the request body this error is, if it says.
    #[must_use]
    pub fn position(&self) -> Option<Pos> {
        self.detail.as_ref().and_then(|detail| detail.position)
    }

    /// Where in the request body this error or the one that caused it is, if either says.
    #[must_use]
    pub fn place(&self) -> Option<Pos> {
        let detail = self.detail.as_ref()?;
        let cause = detail.caused_by.as_ref();
        detail.position.or(detail.reader).or_else(|| cause?.place())
    }
}
