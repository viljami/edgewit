//! Statements with `GROUP BY`, `DISTINCT` or aggregates (ADR 0047, ADR 0239): what the rows are grouped by, the
//! aggregates of each group, and the rows that `HAVING`, `ORDER BY`, `LIMIT` and `OFFSET` leave of them. The groups
//! come from the buckets of a search where it can count them ([`pushed`]), else from the hits ([`hits`]).

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

use serde_json::Value;

use super::{
    SqlError,
    expression::{Bound, Call, Context, Dialect, Expr, Tally, bind},
    kind::Kind,
    memory::Kept,
    parser::{Columns, Order, Select},
    rows::{Column, field_kind, hash_order},
};
use crate::{aggs::composite::value_order, breaker, mapping::Mappings};

pub mod hits;
pub mod pushed;
pub mod running;

/// What starts the names of a group's keys and aggregates, as no field's does.
const KEY: &str = "\u{0}g";
const CALL: &str = "\u{0}a";

/// A grouped statement, typed on the fields it reads.
#[derive(Debug, Clone)]
pub struct Grouping {
    /// The columns of the answer.
    pub columns: Vec<Column>,
    keys: Vec<(Expr, Bound)>,
    calls: Vec<Call>,
    shown: Vec<Bound>,
    having: Option<Bound>,
    order: Vec<(Bound, bool, bool)>,
    distinct: bool,
    offset: u64,
    limit: Option<u64>,
}

/// The groups found so far: each by its keys, with a tally for each aggregate.
#[derive(Debug, Default)]
pub struct Groups {
    places: HashMap<String, usize>,
    found: Vec<(Vec<Value>, Vec<Tally>)>,
    kept: Kept,
}

/// About what a group keeps besides its keys and tallies: its place among the others, twice as many as there are.
const GROUP: usize = 128;

/// What the groups of a statement in `dialect` are called in the error of too many.
fn part(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Sql => "GROUP BY",
        Dialect::Ppl => "stats",
    }
}

impl Grouping {
    /// `select` on an index with `mappings`.
    ///
    /// # Errors
    ///
    /// Those of [`Grouping::new`].
    pub fn of_index(
        select: &Select,
        mappings: &Mappings,
        dialect: Dialect,
    ) -> Result<Self, SqlError> {
        let every = hash_order(mappings.properties.keys().cloned().collect());
        Self::new(select, &every, dialect, &|name| {
            field_kind(name, mappings).map(Kind::from)
        })
    }

    /// `select` in `dialect` on rows whose fields have the types `field` gives; `*` is `every` field.
    ///
    /// # Errors
    ///
    /// What `field` answers for a field, a function or an aggregate given what it does not take, and a field that is
    /// shown without being grouped by where there is no `GROUP BY`.
    pub fn new(
        select: &Select,
        every: &[String],
        dialect: Dialect,
        field: &dyn Fn(&str) -> Result<Kind, SqlError>,
    ) -> Result<Self, SqlError> {
        let columns: Vec<(&str, Option<&str>, Expr)> = match &select.columns {
            Columns::All => every
                .iter()
                .map(|name| (name.as_str(), None, Expr::Field(name.clone())))
                .collect(),
            Columns::Named(columns) => columns
                .iter()
                .map(|column| {
                    let name = column.item.name();
                    (name, column.alias.as_deref(), column.item.expr())
                })
                .collect(),
        };
        let mut aggregates = Vec::new();
        for expr in columns
            .iter()
            .map(|(.., expr)| expr)
            .chain(&select.having)
            .chain(select.order.iter().map(|order| &order.expr))
        {
            expr.aggregates(&mut aggregates);
        }
        let group: Vec<Expr> = if select.group.is_empty() && aggregates.is_empty() {
            columns.iter().map(|(.., expr)| expr.clone()).collect()
        } else {
            select.group.clone()
        };
        let keys = group
            .into_iter()
            .map(|expr| Ok((expr.clone(), bind(&expr, dialect, field)?)))
            .collect::<Result<Vec<_>, SqlError>>()?;
        let calls = aggregates
            .iter()
            .map(|aggregate| Call::new(aggregate.clone(), dialect, field))
            .collect::<Result<Vec<_>, _>>()?;

        // What is shown reads the keys and the aggregates of a group. A field that is no key has no value there.
        let on_group = |expr: &Expr| {
            expr.replaced(&|part| {
                if let Some(at) = keys.iter().position(|(key, _)| key == part) {
                    return Some(Expr::Field(format!("{KEY}{at}")));
                }
                let Expr::Aggregate(aggregate) = part else {
                    return None;
                };
                let at = aggregates.iter().position(|known| *known == **aggregate)?;
                Some(Expr::Field(format!("{CALL}{at}")))
            })
        };
        let kind = |name: &str| match place(name) {
            Some(Place::Key(at)) => Ok(keys[at].1.kind.clone()),
            Some(Place::Call(at)) => Ok(calls[at].kind.clone()),
            None => field(name),
        };
        let bound = |expr: &Expr| bind(&on_group(expr), dialect, &kind);
        let mut shown = Vec::new();
        let mut answered = Vec::new();
        for (name, alias, expr) in &columns {
            if keys.is_empty() {
                let mut read = Vec::new();
                on_group(expr).fields(&mut read);
                if let Some(missing) = read.iter().find(|name| place(name).is_none()) {
                    field(missing)?;
                    return Err(SqlError::semantic(format!(
                        "Explicit GROUP BY clause is required because expression [{name}] contains non-aggregated \
                         column"
                    )));
                }
            }
            let bound = bound(expr)?;
            answered.push(Column {
                alias: alias.map(str::to_owned),
                ..Column::plain(*name, bound.kind.clone())
            });
            shown.push(bound);
        }
        let order = |order: &Order| Ok((bound(&order.expr)?, order.ascending, order.nulls_first));
        Ok(Self {
            shown,
            having: select.having.as_ref().map(bound).transpose()?,
            order: select
                .order
                .iter()
                .map(order)
                .collect::<Result<_, SqlError>>()?,
            columns: answered,
            keys,
            calls,
            distinct: select.distinct,
            offset: select.offset,
            limit: select.limit,
        })
    }

    /// The grouping, on rows that were counted before: there the sum of no value is `NULL`.
    #[must_use]
    pub fn of_rows(mut self) -> Self {
        for call in &mut self.calls {
            call.is_zero = false;
        }
        self
    }

    /// Adds the row that `field` reads to its group.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed, and more groups than the node has memory for.
    pub fn add(
        &self,
        groups: &mut Groups,
        context: &Context,
        field: &dyn Fn(&str) -> Value,
    ) -> Result<(), SqlError> {
        let keys = self
            .keys
            .iter()
            .map(|(_, key)| key.evaluate(context, field))
            .collect::<Result<_, _>>()?;
        let tallies = groups.at(keys, &self.calls, context.dialect)?;
        let mut grown = 0;
        for (tally, call) in tallies.iter_mut().zip(&self.calls) {
            grown += tally.add(call, context, field)?;
        }
        groups
            .kept
            .grew(grown, part(context.dialect), context.dialect)
    }

    /// The rows of `groups`, in the order of their keys, `NULL` first, then as `HAVING`, `ORDER BY`, `OFFSET` and
    /// `LIMIT` have them.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed, and more rows than the node has memory for.
    pub fn rows(&self, mut groups: Groups, context: &Context) -> Result<Vec<Vec<Value>>, SqlError> {
        if self.keys.is_empty() {
            // Without a `GROUP BY` the one group shows even when it has no rows.
            groups.at(Vec::new(), &self.calls, context.dialect)?;
        }
        let Groups {
            places,
            mut found,
            mut kept,
        } = groups;
        drop(places);
        found.sort_by(|(left, _), (right, _)| {
            left.iter()
                .zip(right)
                .map(|(left, right)| value_order(Some(left), Some(right)))
                .find(|ordering| ordering.is_ne())
                .unwrap_or(Ordering::Equal)
        });
        let mut table: Vec<(Vec<Value>, Vec<Value>)> = Vec::new();
        let mut seen = HashSet::new();
        for (keys, tallies) in found {
            let values: Vec<Value> = tallies
                .iter()
                .zip(&self.calls)
                .map(|(tally, call)| tally.value(call))
                .collect();
            let read = |name: &str| of_group(&keys, &values, name);
            if let Some(having) = &self.having
                && !having.is_met(context, &read)?
            {
                continue;
            }
            let row = self
                .shown
                .iter()
                .map(|shown| shown.evaluate(context, &read))
                .collect::<Result<Vec<_>, _>>()?;
            let part = part(context.dialect);
            if self.distinct {
                let text = Value::Array(row.clone()).to_string();
                kept.grew(text.len(), part, context.dialect)?;
                if !seen.insert(text) {
                    continue;
                }
            }
            let size = row.iter().map(breaker::size_of).sum();
            kept.grew(size, part, context.dialect)?;
            let order = self
                .order
                .iter()
                .map(|(by, ..)| by.evaluate(context, &read))
                .collect::<Result<_, _>>()?;
            table.push((order, row));
        }
        table.sort_by(|(left, _), (right, _)| {
            self.order
                .iter()
                .zip(left.iter().zip(right))
                .map(|((_, ascending, nulls_first), pair)| {
                    compare_values(pair, *ascending, *nulls_first)
                })
                .find(|ordering| ordering.is_ne())
                .unwrap_or(Ordering::Equal)
        });
        let count = |rows: u64| usize::try_from(rows).unwrap_or(usize::MAX);
        Ok(table
            .into_iter()
            .skip(count(self.offset))
            .take(self.limit.map_or(usize::MAX, count))
            .map(|(_, row)| row)
            .collect())
    }
}

impl Groups {
    /// The tallies of the group with `keys`, new ones for `calls` where there is none yet.
    ///
    /// # Errors
    ///
    /// More groups than the node has memory for.
    fn at(
        &mut self,
        keys: Vec<Value>,
        calls: &[Call],
        dialect: Dialect,
    ) -> Result<&mut Vec<Tally>, SqlError> {
        let place = Value::Array(keys);
        let next = self.found.len();
        let text = place.to_string();
        let length = text.len();
        let at = *self.places.entry(text).or_insert(next);
        if at == next {
            let tallies: Vec<Tally> = calls.iter().map(Tally::new).collect();
            let sizes: usize = tallies.iter().map(Tally::size).sum();
            let size = GROUP + length + breaker::size_of(&place) + sizes;
            self.kept.grew(size, part(dialect), dialect)?;
            if let Value::Array(keys) = place {
                self.found.push((keys, tallies));
            }
        }
        Ok(&mut self.found[at].1)
    }
}

/// What a name stands for on a group.
enum Place {
    Key(usize),
    Call(usize),
}

/// The value that `name` stands for on a group with `keys` and the `values` of its aggregates.
fn of_group(keys: &[Value], values: &[Value], name: &str) -> Value {
    match place(name) {
        Some(Place::Key(at)) => keys[at].clone(),
        Some(Place::Call(at)) => values[at].clone(),
        None => Value::Null,
    }
}

fn place(name: &str) -> Option<Place> {
    let at = |prefix: &str| name.strip_prefix(prefix)?.parse().ok();
    at(KEY)
        .map(Place::Key)
        .or_else(|| at(CALL).map(Place::Call))
}

/// How two values compare: numbers as numbers, strings and booleans as themselves; `None` with `null` or across
/// kinds.
pub(crate) fn compare(left: &Value, right: &Value) -> Option<Ordering> {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left.as_f64()?.partial_cmp(&right.as_f64()?),
        (Value::String(left), Value::String(right)) => Some(left.cmp(right)),
        (Value::Bool(left), Value::Bool(right)) => Some(left.cmp(right)),
        _ => None,
    }
}

/// The order of two values: `null` first or last whichever way the others go.
pub(crate) fn compare_values(
    (left, right): (&Value, &Value),
    ascending: bool,
    nulls_first: bool,
) -> Ordering {
    let null = if nulls_first {
        Ordering::Less
    } else {
        Ordering::Greater
    };
    match (left.is_null(), right.is_null()) {
        (true, true) => Ordering::Equal,
        (true, false) => null,
        (false, true) => null.reverse(),
        (false, false) => {
            let ordering = compare(left, right).unwrap_or(Ordering::Equal);
            if ascending {
                ordering
            } else {
                ordering.reverse()
            }
        }
    }
}

#[cfg(test)]
mod tests;
