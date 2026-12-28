//! The window functions of a statement (ADR 0418): each gives a value for every row that the `WHERE` leaves, which the
//! statement then reads as a field.

use std::cmp::Ordering;

use serde_json::Value;

use super::{Join, Place, Rows};
use crate::{
    aggs::composite::value_order,
    breaker,
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{Bound, By, Call, Expr, Function as Aggregated, Over, Tally, Window, bind},
        kind::Kind,
        memory,
        parser::{Columns, Item, Select},
    },
};

/// What starts the names of the windows, as no field's does.
const WINDOW: &str = "\u{0}w";

/// What the values are called in the error of too much memory.
const WHAT: &str = "OVER";

/// How many rows are gone through between two looks at whether somebody still waits.
const PACE: usize = 4096;

/// A window function, typed on the fields it reads.
#[derive(Debug)]
pub(super) struct Typed {
    partition: Vec<Bound>,
    order: Vec<(Bound, bool, bool)>,
    function: Function,
}

#[derive(Debug)]
enum Function {
    RowNumber,
    Rank,
    DenseRank,
    Aggregate(Box<Call>),
}

/// A row by its place, with the values that it is put in order by.
struct Keyed {
    row: usize,
    partition: Vec<Value>,
    order: Vec<Value>,
}

impl Join {
    /// Types each window function of the statement, and has the statement read its values as a field of one more table.
    pub(super) fn with_windows(&mut self) -> Result<(), SqlError> {
        let mut windows: Vec<Window> = Vec::new();
        for column in self.select.columns.named() {
            column.item.expr().windows(&mut windows);
        }
        for order in &self.select.order {
            order.expr.windows(&mut windows);
        }
        let table = self.tables.len();
        for (column, window) in windows.iter().enumerate() {
            let (typed, kind) = self.typed(window)?;
            self.windows.push(typed);
            let place = Place {
                table,
                column,
                kind,
            };
            self.places.insert(format!("{WINDOW}{column}"), place);
        }
        read_as_fields(&mut self.select, &windows);
        Ok(())
    }

    fn typed(&self, window: &Window) -> Result<(Typed, Kind), SqlError> {
        let dialect = self.context.dialect;
        let field = |name: &str| self.kind(name);
        let bound = |expr: &Expr| bind(expr, dialect, &field);
        let partition = window.partition.iter().map(bound);
        let order = window.order.iter().map(
            |By {
                 expr,
                 ascending,
                 nulls_first,
             }| Ok((bound(expr)?, *ascending, *nulls_first)),
        );
        let integer = || Kind::from(FieldType::Integer);
        let (function, kind) = match &window.function {
            Over::RowNumber => (Function::RowNumber, integer()),
            Over::Rank => (Function::Rank, integer()),
            Over::DenseRank => (Function::DenseRank, integer()),
            Over::Aggregate(aggregate) => {
                let mut call = Call::new(aggregate.clone(), dialect, &field)?;
                call.is_zero = false;
                let kind = call.kind.clone();
                (Function::Aggregate(Box::new(call)), kind)
            }
        };
        let typed = Typed {
            partition: partition.collect::<Result<_, _>>()?,
            order: order.collect::<Result<_, SqlError>>()?,
            function,
        };
        Ok((typed, kind))
    }

    /// The `rows` that meet the statement's conditions, in the order of its last window, with the values of all windows.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed, and more than the node has memory for.
    pub(super) fn over(&self, mut rows: Rows) -> Result<Rows, SqlError> {
        let dialect = self.context.dialect;
        let mut found: Vec<Vec<u32>> = Vec::new();
        for tuple in rows.tuples() {
            if self.is_met(&self.rest, &rows, tuple)? {
                found.push(tuple.to_vec());
            }
        }
        let each = size_of::<Vec<u32>>() + size_of::<Vec<Value>>();
        rows.kept.grew(found.len() * each, WHAT, dialect)?;
        let mut values: Vec<Vec<Value>> = vec![Vec::new(); found.len()];
        let mut places: Vec<usize> = (0..found.len()).collect();
        for window in &self.windows {
            let sorted = self.sorted(window, &rows, (&found, &places))?;
            places = sorted.iter().map(|keyed| keyed.row).collect();
            let mut grown = 0;
            self.numbered(window, &sorted, (&rows, &found), &mut |row, value| {
                grown += breaker::size_of(&value);
                values[row].push(value);
            })?;
            rows.kept.grew(grown, WHAT, dialect)?;
        }
        rows.with(values, places.iter().map(|place| (*place, &found[*place])));
        Ok(rows)
    }

    /// The rows at `places` in the order of `window`: the parts one after another, each in the order asked for.
    fn sorted(
        &self,
        window: &Typed,
        rows: &Rows,
        (found, places): (&[Vec<u32>], &[usize]),
    ) -> Result<Vec<Keyed>, SqlError> {
        let mut kept = memory::Kept::default();
        let mut sorted = Vec::with_capacity(places.len());
        for row in places {
            let read = |name: &str| rows.value(&self.places, &found[*row], name);
            let of = |bound: &Bound| bound.evaluate(&self.context, &read);
            let keyed = Keyed {
                row: *row,
                partition: window.partition.iter().map(of).collect::<Result<_, _>>()?,
                order: window
                    .order
                    .iter()
                    .map(|(by, ..)| of(by))
                    .collect::<Result<_, _>>()?,
            };
            let values = keyed.partition.iter().chain(&keyed.order);
            let size = size_of::<Keyed>() + values.map(breaker::size_of).sum::<usize>();
            kept.grew(size, WHAT, self.context.dialect)?;
            sorted.push(keyed);
        }
        sorted.sort_by(|left, right| parts(left, right).then_with(|| window.compared(left, right)));
        Ok(sorted)
    }

    /// Gives `take` the value of `window` for each row of `sorted`.
    fn numbered(
        &self,
        window: &Typed,
        sorted: &[Keyed],
        (rows, found): (&Rows, &[Vec<u32>]),
        take: &mut dyn FnMut(usize, Value),
    ) -> Result<(), SqlError> {
        let mut kept = memory::Kept::default();
        for part in sorted.chunk_by(|left, right| parts(left, right).is_eq()) {
            let mut before = 0_usize;
            let mut tally = match &window.function {
                Function::Aggregate(call) => Some((call, Tally::new(call))),
                _ => None,
            };
            let equals = part.chunk_by(|left, right| window.compared(left, right).is_eq());
            for (number, equal) in (1_usize..).zip(equals) {
                if let Some((call, tally)) = &mut tally {
                    for (at, keyed) in equal.iter().enumerate() {
                        if at.is_multiple_of(PACE) {
                            memory::check(self.context.dialect)?;
                        }
                        let read = |name: &str| rows.value(&self.places, &found[keyed.row], name);
                        let grown = tally.add(call, &self.context, &read)?;
                        kept.grew(grown, WHAT, self.context.dialect)?;
                    }
                }
                let shared = match &window.function {
                    Function::RowNumber => None,
                    Function::Rank => Some(Value::from(before + 1)),
                    Function::DenseRank => Some(Value::from(number)),
                    Function::Aggregate(_) => {
                        tally.as_ref().map(|(call, tally)| up_to_here(call, tally))
                    }
                };
                for keyed in equal {
                    before += 1;
                    take(keyed.row, shared.clone().unwrap_or_else(|| before.into()));
                }
            }
        }
        Ok(())
    }
}

impl Typed {
    fn compared(&self, left: &Keyed, right: &Keyed) -> Ordering {
        let pairs = left.order.iter().zip(&right.order).zip(&self.order);
        pairs
            .map(|((left, right), (_, ascending, nulls_first))| {
                let ordering = value_order(Some(left), Some(right));
                let is_turned = if left.is_null() || right.is_null() {
                    !nulls_first
                } else {
                    !ascending
                };
                if is_turned {
                    ordering.reverse()
                } else {
                    ordering
                }
            })
            .find(|ordering| ordering.is_ne())
            .unwrap_or(Ordering::Equal)
    }
}

/// The value of `tally`. As in OpenSearch the variance of one row is 0 here, though a group of one row has none.
fn up_to_here(call: &Call, tally: &Tally) -> Value {
    match (call.aggregate.function, tally) {
        (Aggregated::VarSamp | Aggregated::StddevSamp, Tally::Numbers(1, ..)) => 0.0.into(),
        _ => tally.value(call),
    }
}

/// The order of the parts that two rows are in, `NULL` first.
fn parts(left: &Keyed, right: &Keyed) -> Ordering {
    let pairs = left.partition.iter().zip(&right.partition);
    pairs
        .map(|(left, right)| value_order(Some(left), Some(right)))
        .find(|ordering| ordering.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// Has `select` read the value of each of `windows` as a field.
fn read_as_fields(select: &mut Select, windows: &[Window]) {
    let of = |expr: &Expr| {
        expr.replaced(&|part| {
            let Expr::Window(window) = part else {
                return None;
            };
            let at = windows.iter().position(|known| known == &**window)?;
            Some(Expr::Field(format!("{WINDOW}{at}")))
        })
    };
    if let Columns::Named(columns) = &mut select.columns {
        for column in columns {
            if let Item::Expression(expression) = &mut column.item {
                expression.expr = of(&expression.expr);
            }
        }
    }
    for order in &mut select.order {
        order.expr = of(&order.expr);
    }
}

#[cfg(test)]
mod tests;
