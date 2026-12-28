//! A statement with window functions (ADR 0418) as one on the rows of its tables, which are all known before the first
//! number is given. With groups, it reads the rows of a `SELECT` that has them.

use std::cell::RefCell;

use super::{Column, Columns, Expression, How, Item, Select, Source, Table};
use crate::sql::{
    SqlError,
    expression::{Expr, Window},
};

/// What starts the names of the columns that the `SELECT` with the groups has, as no field's does.
const PART: &str = "\u{0}p";

impl Select {
    /// The statement ready for its window functions, as it is where it has none.
    ///
    /// # Errors
    ///
    /// A window function where there are no rows for it yet.
    pub(super) fn windowed(self) -> Result<Self, SqlError> {
        let shown = self.shown();
        let mut windows = Vec::new();
        for expr in &shown {
            expr.windows(&mut windows);
        }
        let ons = self.tables.iter().filter_map(|table| table.on.as_ref());
        let is_early = |expr: &Expr| expr.has_window();
        if self.filter.iter().any(is_early)
            || self.group.iter().any(is_early)
            || self.having.iter().any(is_early)
            || ons.into_iter().any(is_early)
            || windows.iter().any(Window::holds_window)
        {
            return Err(SqlError::semantic(
                "A window function can only be in the columns and the ORDER BY of a SELECT",
            ));
        }
        if windows.is_empty() {
            return Ok(self);
        }
        if !self.reads() {
            return Err(SqlError::semantic("A window function needs a FROM"));
        }
        let has_groups = !self.group.is_empty()
            || self.having.is_some()
            || shown.iter().any(Expr::has_aggregate);
        Ok(if has_groups {
            self.on_groups()
        } else if self.index.is_empty() {
            self
        } else {
            self.as_table()
        })
    }

    /// The expressions of its columns and of its `ORDER BY`.
    fn shown(&self) -> Vec<Expr> {
        let columns = self.columns.named().iter().map(|column| column.item.expr());
        columns
            .chain(self.order.iter().map(|order| order.expr.clone()))
            .collect()
    }

    /// The statement on the rows of one that has the groups, and a column for each part of a group that this one shows.
    fn on_groups(self) -> Self {
        let parts: RefCell<Vec<Expr>> = RefCell::default();
        let of = |expr: &Expr| {
            expr.replaced(&|part| {
                let is_part = self.group.contains(part)
                    || matches!(part, Expr::Field(_) | Expr::Aggregate(_));
                is_part.then(|| {
                    let mut parts = parts.borrow_mut();
                    let at = parts.iter().position(|known| known == part);
                    let at = at.unwrap_or_else(|| {
                        parts.push(part.clone());
                        parts.len() - 1
                    });
                    Expr::Field(format!("{PART}{at}"))
                })
            })
        };
        let columns = self.columns.named().iter().map(|column| Column {
            item: Item::Expression(Expression {
                expr: of(&column.item.expr()),
                name: column.item.name().to_owned(),
            }),
            alias: column.alias.clone(),
        });
        let columns = Columns::Named(columns.collect());
        let mut order = self.order.clone();
        for order in &mut order {
            order.expr = of(&order.expr);
        }
        let (distinct, limit, offset) = (self.distinct, self.limit, self.offset);
        let parts = parts.into_inner().into_iter().enumerate();
        let grouped = Self {
            distinct: false,
            columns: Columns::Named(
                parts
                    .map(|(at, expr)| Column {
                        item: Item::Expression(Expression {
                            name: expr.to_string(),
                            expr,
                        }),
                        alias: Some(format!("{PART}{at}")),
                    })
                    .collect(),
            ),
            order: Vec::new(),
            limit: None,
            offset: 0,
            ..self
        };
        Self {
            distinct,
            columns,
            tables: vec![Table {
                source: Source::Select(Box::new(grouped)),
                name: String::new(),
                shown: String::new(),
                how: How::Inner,
                on: None,
            }],
            order,
            limit,
            offset,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests;
