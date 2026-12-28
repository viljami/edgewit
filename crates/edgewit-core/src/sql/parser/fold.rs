//! A `SELECT` from a `SELECT` as one (ADR 0331), so that the index answers what it can: `SELECT n FROM (SELECT a + 1 AS n
//! FROM ex WHERE b) AS t WHERE n > 2` is `SELECT a + 1 FROM ex WHERE b AND a + 1 > 2`, its column still named `n`.

use super::{Column, Columns, Expression, Item, Order, Select};
use crate::sql::{
    SqlError,
    expression::{Expr, Join},
};

/// Whether the rows of `inner` are the documents of its index, one for one and all that its condition finds.
fn is_open(inner: &Select) -> bool {
    !inner.index.is_empty()
        && !inner.is_grouped()
        && inner.limit.is_none()
        && inner.offset == 0
        && !has_every(inner)
}

/// Whether `select` has columns beside `*`, whose names only the index tells.
fn has_every(select: &Select) -> bool {
    select.columns.named().iter().any(Column::is_every)
}

/// `outer`, which reads the rows of `inner`, as one statement; `None` where the rows of `inner` must be known first.
///
/// # Errors
///
/// A field that `inner` does not show.
pub(super) fn folded(outer: &Select, inner: &Select) -> Result<Option<Select>, SqlError> {
    if !is_open(inner) || has_every(outer) {
        return Ok(None);
    }
    let of = |expr: &Expr| -> Result<Expr, SqlError> {
        let mut names = Vec::new();
        expr.fields(&mut names);
        if let Some(missing) = names.iter().find(|name| shown(inner, name).is_none()) {
            return Err(SqlError::unknown_field(missing));
        }
        Ok(expr.replaced(&|part| match part {
            Expr::Field(name) => shown(inner, name),
            _ => None,
        }))
    };
    let all = |exprs: &[Expr]| exprs.iter().map(of).collect::<Result<Vec<_>, _>>();
    let columns = match (&outer.columns, &inner.columns) {
        (Columns::All, Columns::All) => Columns::All,
        (Columns::All, Columns::Named(columns)) => Columns::Named(
            columns
                .iter()
                .map(|column| named(column.name(), None, column.item.expr()))
                .collect(),
        ),
        (Columns::Named(columns), _) => Columns::Named(
            columns
                .iter()
                .map(|column| {
                    let expr = of(&column.item.expr())?;
                    Ok(named(column.item.name(), column.alias.clone(), expr))
                })
                .collect::<Result<_, SqlError>>()?,
        ),
    };
    let own = outer.filter.as_ref().map(of).transpose()?;
    let filter = match (inner.filter.clone(), own) {
        (Some(first), Some(own)) => Some(Expr::Join(Join::And, Box::new(first), Box::new(own))),
        (first, own) => first.or(own),
    };
    let order = outer.order.iter().map(|order| {
        Ok(Order {
            expr: of(&order.expr)?,
            ..order.clone()
        })
    });
    Ok(Some(Select {
        distinct: outer.distinct,
        columns,
        index: inner.index.clone(),
        tables: Vec::new(),
        filter,
        group: all(&outer.group)?,
        having: outer.having.as_ref().map(of).transpose()?,
        order: order.collect::<Result<_, SqlError>>()?,
        limit: outer.limit,
        offset: outer.offset,
    }))
}

/// What the column `name` of `inner` shows, or a field in an object that a column shows.
fn shown(inner: &Select, name: &str) -> Option<Expr> {
    let Columns::Named(columns) = &inner.columns else {
        return Some(Expr::Field(name.to_owned()));
    };
    if let Some(column) = columns.iter().find(|column| column.name() == name) {
        return Some(column.item.expr());
    }
    columns.iter().find_map(|column| {
        let inside = name.strip_prefix(column.name())?.strip_prefix('.')?;
        match &column.item {
            Item::Field(field) => Some(Expr::Field(format!("{field}.{inside}"))),
            Item::Expression(_) => None,
        }
    })
}

/// The column `expr`, shown as `name`.
fn named(name: &str, alias: Option<String>, expr: Expr) -> Column {
    let item = match expr {
        Expr::Field(field) if field == name => Item::Field(field),
        expr => Item::Expression(Expression {
            expr,
            name: name.to_owned(),
        }),
    };
    Column { item, alias }
}

#[cfg(test)]
mod tests;
