//! Hits sorted by a `keyword` or an `ip` first: a document whose text cannot be kept is told by the place of the text among
//! those of the segment, a number, without reading the text.

use std::ops::Range;

use tantivy::DocId;

use super::SegmentHits;
use crate::search::{
    column::texts::ord_from,
    request::{Missing, SortMode},
    sort::{Key, SortKind, best},
};

impl SegmentHits {
    /// Whether the first text that `doc` sorts by comes after that of the last hit kept, or before that of
    /// `search_after`.
    pub(super) fn outside_ords(&mut self, doc: DocId) -> bool {
        let Some(field) = self.fields.first() else {
            return false;
        };
        if !matches!(field.kind, SortKind::Keyword | SortKind::Ip) {
            return false;
        }
        let Some(column) = self
            .keys
            .first_columns()
            .and_then(|columns| columns.only_text())
        else {
            return false;
        };
        let mut ords = column.term_ords(doc);
        let best = if field.spec.mode.unwrap_or(best(field.spec.descending)) == SortMode::Max {
            ords.max()
        } else {
            ords.next().map(|first| ords.fold(first, u64::min))
        };
        let last = self.worst.as_ref().and_then(|keys| keys.first());
        let Some(ord) = best else {
            // Without a text it comes last.
            return field.spec.missing == Missing::Last && matches!(last, Some(Key::Text(Some(_))));
        };
        if self.ords.is_none() {
            // A text equal to one of these can be kept only when another entry of the sort decides.
            let only = self.fields.len() == 1;
            let after = self.after.as_ref().and_then(|keys| keys.first());
            let place = |key: Option<&Key>, is_end: bool| match key {
                Some(Key::Text(Some(text))) if only == is_end => ord_from(column, text),
                Some(Key::Text(Some(text))) => ord_from(column, &format!("{text}\0")),
                _ => None,
            };
            let (first, last) = if field.spec.descending {
                (last, after)
            } else {
                (after, last)
            };
            let start = place(first, false).unwrap_or(0);
            let end = place(last, true).unwrap_or(u64::MAX);
            self.ords = Some(start..end);
        }
        self.ords
            .as_ref()
            .is_some_and(|kept: &Range<u64>| !kept.contains(&ord))
    }
}
