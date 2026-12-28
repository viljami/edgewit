//! The answer of a statement from the rows of its tables: groups, or a row for each, in the order asked for.

use std::cmp::Ordering;

use serde_json::Value;

use super::{Join, Rows, rows::WHAT};
use crate::{
    breaker,
    sql::{
        SqlError,
        expression::{Bound, Expr, bind},
        grouped::{Grouping, Groups, compare_values},
        parser::Columns,
        rows::Column,
    },
};

impl Join {
    /// The columns and the rows of the answer.
    ///
    /// # Errors
    ///
    /// Those of [`Grouping::new`], a value that cannot be computed, and more rows than the node has memory for.
    pub fn answer(&self, mut rows: Rows) -> Result<(Vec<Column>, Vec<Vec<Value>>), SqlError> {
        if !self.windows.is_empty() {
            rows = self.over(rows)?;
        }
        let kept = std::mem::take(&mut rows.kept);
        let answer = if self.select.is_grouped() {
            self.grouped(&rows)
        } else {
            self.each(&rows)
        };
        drop(kept);
        answer
    }

    fn grouped(&self, rows: &Rows) -> Result<(Vec<Column>, Vec<Vec<Value>>), SqlError> {
        let dialect = self.context.dialect;
        let grouping = Grouping::new(&self.select, &[], dialect, &|name| self.kind(name))?;
        let mut groups = Groups::default();
        for tuple in rows.tuples() {
            if self.is_met(&self.rest, rows, tuple)? {
                let read = |name: &str| rows.value(&self.places, tuple, name);
                grouping.add(&mut groups, &self.context, &read)?;
            }
        }
        let found = grouping.rows(groups, &self.context)?;
        Ok((grouping.columns, found))
    }

    fn each(&self, rows: &Rows) -> Result<(Vec<Column>, Vec<Vec<Value>>), SqlError> {
        let bound = |expr: &Expr| bind(expr, self.context.dialect, &|name| self.kind(name));
        let mut columns = Vec::new();
        let mut shown = Vec::new();
        if let Columns::Named(named) = &self.select.columns {
            for column in named {
                let expr = column.item.expr();
                let value = bound(&expr)?;
                columns.push(Column {
                    alias: column.alias.clone(),
                    ..Column::plain(column.item.name(), value.kind.clone())
                });
                shown.push((expr, value));
            }
        }
        let order = self
            .select
            .order
            .iter()
            .map(|order| Ok((bound(&order.expr)?, order.ascending, order.nulls_first)))
            .collect::<Result<Vec<(Bound, bool, bool)>, SqlError>>()?;
        let count = |rows: u64| usize::try_from(rows).unwrap_or(usize::MAX);
        let skipped = count(self.select.offset);
        let most = self
            .select
            .limit
            .map_or(self.most, |limit| limit.min(self.most));
        let wanted = skipped.saturating_add(count(most));

        let mut found: Vec<(Vec<Value>, &[u32])> = Vec::new();
        let mut kept = crate::sql::memory::Kept::default();
        for tuple in rows.tuples() {
            if order.is_empty() && found.len() >= wanted {
                break;
            }
            if !self.is_met(&self.rest, rows, tuple)? {
                continue;
            }
            let read = |name: &str| rows.value(&self.places, tuple, name);
            let keys = order
                .iter()
                .map(|(by, ..)| by.evaluate(&self.context, &read))
                .collect::<Result<Vec<_>, _>>()?;
            let size = 48 + keys.iter().map(breaker::size_of).sum::<usize>();
            kept.grew(size, WHAT, self.context.dialect)?;
            found.push((keys, tuple));
        }
        found.sort_by(|(left, _), (right, _)| {
            order
                .iter()
                .zip(left.iter().zip(right))
                .map(|((_, ascending, nulls_first), pair)| {
                    compare_values(pair, *ascending, *nulls_first)
                })
                .find(|ordering| ordering.is_ne())
                .unwrap_or(Ordering::Equal)
        });
        let mut answered = Vec::new();
        for (_, tuple) in found.into_iter().take(wanted).skip(skipped) {
            let read = |name: &str| rows.value(&self.places, tuple, name);
            let row = shown
                .iter()
                .map(|(expr, value)| match expr {
                    // As it is, with all its digits.
                    Expr::Field(name) => Ok(read(name)),
                    _ => value.evaluate(&self.context, &read),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let size = row.iter().map(breaker::size_of).sum();
            kept.grew(size, WHAT, self.context.dialect)?;
            answered.push(row);
        }
        Ok((columns, answered))
    }
}
