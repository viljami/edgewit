//! The order of the rows (ADR 0048, ADR 0408): `sort` and `reverse`. Each sorted row knows its rank, so that `reverse` can turn
//! the order around where the sorted fields are gone, and leave the rows that were equal as they were.

use std::{cmp::Ordering, net::IpAddr};

use serde_json::{Map, Value};

use super::Table;
use crate::{
    ppl::illegal,
    sql::{
        SqlError,
        expression::{Bound, Context, Dialect, Expr},
        grouped,
        parser::Order,
    },
};

/// Where a row keeps its rank, as no field is called.
const RANK: &str = "\u{0}rank";

/// The field whose order `reverse` turns around where none was asked for: the newest first.
const TIMESTAMP: &str = "@timestamp";

/// What a row is sorted by.
enum Key {
    Value(Box<Bound>),
    /// The field that has the address.
    Address(String),
}

/// A row and the values that it is sorted by.
type Keyed = (Vec<Value>, Map<String, Value>);

impl Table {
    /// The table, whose rows the search has sorted by `order`, with their ranks.
    ///
    /// # Errors
    ///
    /// Those of [`Table::sort`].
    pub fn sorted(mut self, order: &[Order]) -> Result<Self, SqlError> {
        if order.is_empty() {
            return Ok(self);
        }
        let rows = self.keyed(order)?;
        self.rank(rows, order);
        Ok(self)
    }

    /// The rows by `order`, equal ones as they were.
    pub(super) fn sort(mut self, order: &[Order]) -> Result<Self, SqlError> {
        let mut rows = self.keyed(order)?;
        rows.sort_by(|(left, _), (right, _)| by(order, left, right));
        self.rank(rows, order);
        Ok(self)
    }

    /// The rows from the last rank to the first; without an order asked for, the newest `@timestamp` first, or as they are.
    pub(super) fn reverse(mut self) -> Result<Self, SqlError> {
        let rank = |row: &Map<String, Value>| row.get(RANK).and_then(Value::as_u64);
        if let Some(last) = self.rows.iter().filter_map(rank).max() {
            for row in &mut self.rows {
                let turned = last - rank(row).unwrap_or(last);
                row.insert(RANK.to_owned(), turned.into());
            }
            self.rows.sort_by_key(|row| rank(row));
            return Ok(self);
        }
        if self.field(TIMESTAMP).is_ok() {
            return self.sort(&[Order {
                field: TIMESTAMP.to_owned(),
                expr: Expr::Field(TIMESTAMP.to_owned()),
                ascending: false,
                nulls_first: true,
            }]);
        }
        Ok(self)
    }

    /// Marks the last row as of another rank than those before it, which are equal.
    pub(super) fn set_apart_last(&mut self) {
        let last = self.rows.len().saturating_sub(1);
        for (at, row) in self.rows.iter_mut().enumerate() {
            row.insert(RANK.to_owned(), u64::from(at == last).into());
        }
        self.ordered = true;
    }

    /// The rows, each with the values that `order` goes by.
    fn keyed(&mut self, order: &[Order]) -> Result<Vec<Keyed>, SqlError> {
        let keys = order
            .iter()
            .map(|by| {
                self.field(&by.field)?;
                Ok(match &by.expr {
                    Expr::Cast(_, kind) if kind == "ip" => Key::Address(by.field.clone()),
                    expr => Key::Value(Box::new(self.bound(expr)?)),
                })
            })
            .collect::<Result<Vec<_>, SqlError>>()?;
        let context = Context::new(Dialect::Ppl);
        std::mem::take(&mut self.rows)
            .into_iter()
            .map(|row| {
                let field = |name: &str| row.get(name).cloned().unwrap_or_default();
                let values = keys.iter().map(|key| match key {
                    Key::Address(name) => address(&field(name)),
                    // A text that is no number has none.
                    Key::Value(bound) => Ok(bound.evaluate(&context, &field).unwrap_or_default()),
                });
                Ok((values.collect::<Result<_, SqlError>>()?, row))
            })
            .collect()
    }

    /// Takes `rows`, which are in `order`, with the rank of each.
    fn rank(&mut self, rows: Vec<Keyed>, order: &[Order]) {
        let mut rank = 0_u64;
        let mut before: Option<Vec<Value>> = None;
        self.rows = rows
            .into_iter()
            .map(|(keys, mut row)| {
                if before
                    .as_ref()
                    .is_some_and(|before| by(order, before, &keys).is_ne())
                {
                    rank += 1;
                }
                row.insert(RANK.to_owned(), rank.into());
                before = Some(keys);
                row
            })
            .collect();
        self.ordered = true;
    }
}

/// The order of two rows by the values that `order` goes by.
fn by(order: &[Order], left: &[Value], right: &[Value]) -> Ordering {
    let values = left.iter().zip(right);
    order
        .iter()
        .zip(values)
        .map(|(by, values)| grouped::compare_values(values, by.ascending, by.nulls_first))
        .find(|ordering| ordering.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// An address as a text that sorts as OpenSearch sorts addresses: an IPv4 address among the IPv6 ones that stand for it.
fn address(value: &Value) -> Result<Value, SqlError> {
    let Value::String(text) = value else {
        return Ok(Value::Null);
    };
    let bytes = match text.parse() {
        Ok(IpAddr::V4(address)) => address.to_ipv6_mapped(),
        Ok(IpAddr::V6(address)) => address,
        Err(_) => return Err(illegal(format!("IP address string '{text}' is not valid."))),
    };
    Ok(format!("{:032x}", bytes.to_bits()).into())
}

#[cfg(test)]
mod tests;
