//! The `SELECT`s in the expressions of a statement (ADR 0332): `a IN (SELECT ...)`, `EXISTS (SELECT ...)` and a `SELECT`
//! that answers one value. Each is answered once, before the statement around it, which then has its answer as constants.

use serde_json::Value;

use super::{
    SqlError,
    expression::Expr,
    kind::Kind,
    parser::{Columns, Select},
    rows::Column,
};

/// The most values that an `IN` compares with: as many as a search takes.
pub(crate) const MOST: usize = 65_536;

/// The statement that answers `part`, a subquery, with the fewest rows that tell the answer; `None` for any other part.
#[must_use]
pub fn asked(part: &Expr) -> Option<Select> {
    let first = |select: &Select, count: u64| {
        let limit = select.limit.map_or(count, |limit| limit.min(count));
        Select {
            limit: Some(limit),
            ..select.clone()
        }
    };
    Some(match part {
        // A second row is a mistake.
        Expr::Select(select) => first(select, 2),
        Expr::Exists(select) => first(select, 1),
        Expr::InSelect(_, select) => {
            let is_whole = select.limit.is_none() && select.offset == 0;
            let is_named = matches!(select.columns, Columns::Named(_));
            if is_whole && is_named && select.reads() && !select.is_grouped() {
                Select {
                    distinct: true,
                    order: Vec::new(),
                    ..(**select).clone()
                }
            } else {
                (**select).clone()
            }
        }
        _ => return None,
    })
}

/// `part`, a subquery, as the constants that `columns` and `rows`, the answer of its statement, are.
///
/// # Errors
///
/// More columns, rows or values than it can stand for.
pub fn answered(part: &Expr, columns: &[Column], rows: Vec<Vec<Value>>) -> Result<Expr, SqlError> {
    if matches!(part, Expr::Exists(_)) {
        return Ok(Expr::Literal((!rows.is_empty()).into()));
    }
    let [column] = columns else {
        let count = columns.len();
        return Err(SqlError::semantic(format!(
            "A subquery in an expression must have one column, but has {count}"
        )));
    };
    let values = rows.into_iter().filter_map(|mut row| row.pop());
    if let Expr::InSelect(value, _) = part {
        // `NULL` equals nothing. Among the values it would make a `NOT IN` find nothing at all.
        let mut found: Vec<Value> = values.filter(|value| !value.is_null()).collect();
        found.sort_by_cached_key(Value::to_string);
        found.dedup();
        if found.len() > MOST {
            return Err(SqlError::illegal_argument(format!(
                "An IN takes at most {MOST} values, but its subquery has {}. A JOIN takes more",
                found.len()
            )));
        }
        let list = found.into_iter().map(Expr::Literal).collect();
        return Ok(Expr::In(value.clone(), list));
    }
    let mut values = values;
    let value = values.next().unwrap_or_default();
    if values.next().is_some() {
        return Err(SqlError::semantic(
            "A subquery that is compared or shown must have at most one row",
        ));
    }
    Ok(typed(value, &column.kind))
}

/// `value` as a constant of the type `kind`, where it alone would read as another.
pub(crate) fn typed(value: Value, kind: &Kind) -> Expr {
    let is_null = value.is_null();
    let value = Expr::Literal(value);
    match kind.core() {
        core @ ("LONG" | "DOUBLE" | "DATE" | "TIME" | "TIMESTAMP" | "IP") if !is_null => {
            Expr::Cast(Box::new(value), core.to_ascii_lowercase())
        }
        _ => value,
    }
}

#[cfg(test)]
mod tests;
