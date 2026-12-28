//! Statements that read several tables, or the rows of a `SELECT` (ADR 0331). Each table is read once, with what its
//! index can tell of the conditions, and only the fields that the statement names. The rows are matched by the `=`s
//! between the tables ([`rows`]), and the statement is answered from them ([`answer`]).

use std::collections::HashMap;

use serde_json::Value;

use super::{
    SqlError,
    expression::{Bound, Context, Expr, Join as Joined, bind},
    filter::{filter, parts},
    kind::Kind,
    parser::{How, Op, Select},
    rows::{Column, Computed, check_condition},
};
use crate::mapping::Mappings;

mod answer;
mod names;
mod narrow;
mod over;
mod rows;

pub use names::Schema;
pub use rows::Rows;

/// A statement on its tables, its names resolved.
#[derive(Debug)]
pub struct Join {
    context: Context,
    /// The statement, each field by the name that the answer shows.
    select: Select,
    /// Where each of these names is.
    places: HashMap<String, Place>,
    tables: Vec<Read>,
    /// What a row must meet at last.
    rest: Vec<Bound>,
    windows: Vec<over::Typed>,
    /// The most rows of an answer without groups.
    most: u64,
}

/// A field of one of the tables.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    table: usize,
    column: usize,
    kind: Kind,
}

/// A table, as the statement reads it.
#[derive(Debug)]
struct Read {
    schema: Schema,
    /// The fields that the statement names, by the table's own names.
    fields: Vec<String>,
    /// What its rows must meet before they are matched, by the table's own names.
    filter: Option<Expr>,
    how: How,
    /// The two sides of each `=` with the tables before it: theirs, and its own.
    keys: Vec<(Bound, Bound)>,
    /// The expression of its own side of each.
    own: Vec<Expr>,
    /// What else a match must meet.
    on: Vec<Bound>,
}

/// How to read the rows of a table that is an index.
#[derive(Debug, Clone)]
pub struct Fetch {
    /// The search for its documents.
    pub body: Value,
    rest: Vec<Computed>,
    fields: Vec<Column>,
}

impl Fetch {
    /// The rows of the documents with `sources`, those that meet the condition.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed.
    pub fn rows(&self, sources: &[Value], context: &Context) -> Result<Vec<Vec<Value>>, SqlError> {
        let mut rows = Vec::new();
        for source in sources {
            let mut is_met = true;
            for condition in &self.rest {
                is_met = is_met && condition.is_met(source, context)?;
            }
            if is_met {
                rows.push(self.fields.iter().map(|field| field.read(source)).collect());
            }
        }
        Ok(rows)
    }
}

impl Join {
    /// `select`, whose tables have the fields of `schemas`, in order. An answer without groups has at most `most` rows.
    ///
    /// # Errors
    ///
    /// A field that no table has, or several, and a function or an operator given what it does not take.
    pub fn new(
        select: &Select,
        schemas: Vec<Schema>,
        (context, most): (Context, u64),
    ) -> Result<Self, SqlError> {
        let mut names = names::Names::new(&select.tables, schemas);
        let on = select
            .tables
            .iter()
            .map(|table| {
                let on = table.on.iter().flat_map(|on| parts(on, Joined::And));
                on.map(|part| names.resolved(part)).collect()
            })
            .collect::<Result<Vec<Vec<Expr>>, _>>()?;
        let select = names.select(select)?;
        let hows: Vec<How> = select.tables.iter().map(|table| table.how).collect();
        let (places, tables) = names.places();
        let mut join = Self {
            context,
            select,
            places,
            tables: tables
                .into_iter()
                .zip(&hows)
                .map(|((schema, fields), how)| Read {
                    schema,
                    fields,
                    filter: None,
                    how: *how,
                    keys: Vec::new(),
                    own: Vec::new(),
                    on: Vec::new(),
                })
                .collect(),
            rest: Vec::new(),
            windows: Vec::new(),
            most,
        };
        join.with_windows()?;
        // A condition holds before a join as after it, unless a later join adds rows that do not meet it.
        let is_early = !hows.iter().any(|how| how.keeps_right());
        let filter = join.select.filter.take();
        for part in filter.iter().flat_map(|filter| parts(filter, Joined::And)) {
            // The first table is matched with none, so only its index can tell.
            let last = join
                .reads(part)
                .into_iter()
                .max()
                .filter(|last| *last > 0 || join.is_index(0));
            match last {
                Some(last) if is_early && hows[last] == How::Inner => join.meet(last, part)?,
                _ => {
                    let bound = join.condition(part)?;
                    join.rest.push(bound);
                }
            }
        }
        for (table, parts) in on.iter().enumerate() {
            for part in parts {
                join.meet(table, part)?;
            }
        }
        Ok(join)
    }

    /// Makes `part` a condition of the match of `table` with those before it: of its own rows, an `=` with the others,
    /// or one that is computed on each pair.
    fn meet(&mut self, table: usize, part: &Expr) -> Result<(), SqlError> {
        let bound = self.condition(part)?;
        let reads = self.reads(part);
        if reads.iter().any(|read| *read > table) {
            return Err(SqlError::semantic(
                "The ON of a JOIN can only name the tables up to that JOIN",
            ));
        }
        if self.is_index(table) && reads == [table] && !self.tables[table].how.keeps_right() {
            let own = self.own(part);
            let read = &mut self.tables[table];
            read.filter = Some(match read.filter.take() {
                Some(filter) => Expr::Join(Joined::And, Box::new(filter), Box::new(own)),
                None => own,
            });
            return Ok(());
        }
        if let Expr::Compare(Op::Eq, left, right) = part {
            let is_own = |side: &Expr| self.reads(side) == [table];
            let is_before = |side: &Expr| {
                let reads = self.reads(side);
                !reads.is_empty() && reads.iter().all(|read| *read < table)
            };
            let swapped = is_own(left) && is_before(right);
            if swapped || is_own(right) && is_before(left) {
                let own = self.own(if swapped { left } else { right });
                if let Some((left, right)) = bound.sides() {
                    let read = &mut self.tables[table];
                    read.own.push(own);
                    read.keys.push(if swapped {
                        (right, left)
                    } else {
                        (left, right)
                    });
                }
                return Ok(());
            }
        }
        self.tables[table].on.push(bound);
        Ok(())
    }

    /// Whether the table `at` its place is read from an index.
    fn is_index(&self, at: usize) -> bool {
        matches!(self.tables[at].schema, Schema::Index(..))
    }

    /// The tables whose fields `expr` reads, each once, in order.
    fn reads(&self, expr: &Expr) -> Vec<usize> {
        let mut names = Vec::new();
        expr.fields(&mut names);
        let mut tables: Vec<usize> = names
            .iter()
            .filter_map(|name| self.places.get(name))
            .map(|place| place.table)
            .collect();
        tables.sort_unstable();
        tables.dedup();
        tables
    }

    /// `expr`, which reads one table, by the names of that table.
    fn own(&self, expr: &Expr) -> Expr {
        expr.replaced(&|part| {
            let Expr::Field(name) = part else {
                return None;
            };
            let place = self.places.get(name)?;
            let name = &self.tables[place.table].fields[place.column];
            Some(Expr::Field(name.clone()))
        })
    }

    fn kind(&self, name: &str) -> Result<Kind, SqlError> {
        let place = self.places.get(name);
        place
            .map(|place| place.kind.clone())
            .ok_or_else(|| SqlError::unknown_field(name))
    }

    fn condition(&self, expr: &Expr) -> Result<Bound, SqlError> {
        let bound = bind(expr, self.context.dialect, &|name| self.kind(name))?;
        check_condition(expr, &bound)?;
        Ok(bound)
    }

    /// How to read the table `at` its place, an index, once those before it are matched as `rows`; `None` for one whose
    /// rows are known.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed.
    pub fn fetch(&self, at: usize, rows: &Rows) -> Result<Option<Fetch>, SqlError> {
        let read = &self.tables[at];
        let Schema::Index(mappings, _) = &read.schema else {
            return Ok(None);
        };
        let mut condition = read.filter.clone();
        for narrow in self.narrow(at, rows)? {
            condition = Some(match condition {
                Some(filter) => Expr::Join(Joined::And, Box::new(filter), Box::new(narrow)),
                None => narrow,
            });
        }
        let found = filter(condition.as_ref(), mappings, &self.context)?;
        Ok(Some(Fetch {
            body: serde_json::json!({"query": found.query, "sort": ["_doc"]}),
            rest: found.rest,
            fields: fields(&read.fields, mappings),
        }))
    }
}

fn fields(names: &[String], mappings: &Mappings) -> Vec<Column> {
    names
        .iter()
        .filter_map(|name| Column::of_field(name.clone(), mappings))
        .collect()
}

#[cfg(test)]
mod tests;
