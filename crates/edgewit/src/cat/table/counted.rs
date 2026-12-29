//! The columns whose cells are in the statistics of a shard, an index or a node (ADR 0465).

use serde_json::Value;

use super::{Cell, Column, Table};
use crate::params;

impl Column {
    /// Whether its cell is worked out of the statistics.
    fn is_worked_out(&self) -> bool {
        self.name.ends_with("memory.total") || self.name.starts_with("last_index_request_")
    }
}

impl Table {
    /// Whether the answer shows or sorts by a column of the statistics.
    pub(in crate::cat) fn counts(&self, query: &[(String, String)]) -> bool {
        let shown = self.shown(params::last(query, "h"));
        let shown = shown.into_iter().map(|(column, _)| column);
        let sorted = self.keys(params::last(query, "s")).unwrap_or_default();
        let sorted = sorted.into_iter().map(|(column, _)| column);
        shown
            .chain(sorted)
            .any(|column| !column.place.is_empty() || column.is_worked_out())
    }

    /// The columns that it shows when `h` names none, as `h` names them.
    pub(in crate::cat) fn usual(&self) -> String {
        let shown: Vec<&str> = self.shown(None).into_iter().map(|(_, name)| name).collect();
        shown.join(",")
    }

    /// What `stats` has for the column `name`.
    pub(in crate::cat) fn counted(&self, name: &str, stats: &Value) -> Option<Cell> {
        let place = self
            .columns
            .iter()
            .find(|column| column.name == name)?
            .place;
        let found = place.split('.').try_fold(stats, |at, part| at.get(part))?;
        let Some(number) = found.as_u64() else {
            return match found {
                Value::String(text) => Some(text.as_str().into()),
                Value::Number(number) => Some(number.to_string().into()),
                _ => None,
            };
        };
        Some(
            if place.ends_with("_in_bytes") || place.contains(".total_bytes_") {
                Cell::Bytes(number)
            } else if place.ends_with("_millis") {
                Cell::Millis(number)
            } else {
                Cell::Number(number)
            },
        )
    }
}
