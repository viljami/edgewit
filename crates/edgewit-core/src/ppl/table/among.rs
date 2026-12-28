//! Whether values are those of one of the rows of a search (ADR 0447): `a in [...]`, `(a, b) in [...]`.

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::Table;
use crate::{
    ppl::{command::named::renamed, illegal},
    sql::{
        SqlError,
        expression::{Bound, Context, Dialect, Expr, Key, bind},
        parser::Op,
    },
};

/// What stands before the name of a column of the search.
const OF_SEARCH: char = '>';

/// How each value is compared with its column: the two as values of one type.
#[derive(Default)]
pub(super) struct Pairs(Vec<(Bound, Bound)>);

/// The rows of a search, by their values.
pub(super) struct Among {
    whole: HashSet<Vec<Key>>,
    /// The rows with a null, of which nobody knows whether it is the value.
    partial: Vec<Vec<Option<Key>>>,
}

impl Pairs {
    /// `values`, of the rows of `table`, and the columns of `search`, as many.
    pub(super) fn new(values: &[Expr], table: &Table, search: &Table) -> Result<Self, SqlError> {
        let kind = |name: &str| match name.strip_prefix(OF_SEARCH) {
            Some(name) => search.field(name).map(|field| field.kind),
            None => table.field(name).map(|field| field.kind),
        };
        let pairs = values.iter().zip(&search.columns).map(|(value, column)| {
            let value = renamed(value, &|name| table.known(name));
            let column = Expr::Field(format!("{OF_SEARCH}{}", column.name));
            let equal = Expr::Compare(Op::Eq, Box::new(value), Box::new(column));
            let sides = bind(&equal, Dialect::Ppl, &kind)?.sides();
            sides.ok_or_else(|| {
                illegal("The values before an IN cannot be compared with its search")
            })
        });
        Ok(Self(pairs.collect::<Result<_, _>>()?))
    }

    /// The values of `row` that are looked for.
    pub(super) fn looked_for(
        &self,
        context: &Context,
        row: &Map<String, Value>,
    ) -> Result<Vec<Option<Key>>, SqlError> {
        let read = |name: &str| row.get(name).cloned().unwrap_or_default();
        let values = self.0.iter().map(|(value, _)| value.key(context, &read));
        values.collect()
    }

    /// The rows of `search` to look among.
    pub(super) fn among(&self, context: &Context, search: &Table) -> Result<Among, SqlError> {
        let mut among = Among {
            whole: HashSet::new(),
            partial: Vec::new(),
        };
        for row in &search.rows {
            let read = |name: &str| {
                let name = name.strip_prefix(OF_SEARCH).unwrap_or(name);
                row.get(name).cloned().unwrap_or_default()
            };
            let keys = self.0.iter().map(|(_, column)| column.key(context, &read));
            let keys = keys.collect::<Result<Vec<_>, _>>()?;
            match keys.iter().cloned().collect::<Option<Vec<_>>>() {
                Some(whole) => {
                    among.whole.insert(whole);
                }
                None => among.partial.push(keys),
            }
        }
        Ok(among)
    }
}

/// Whether `row` may have `values`: a null of its may be any.
fn may_be(values: &[Option<Key>], row: &[Option<Key>]) -> bool {
    let mut pairs = values.iter().zip(row);
    pairs.all(|(value, own)| own.is_none() || value == own)
}

impl Among {
    /// Whether one of the rows has `values`, `None` where a null leaves it open. As in the plugin, a null among `values`
    /// leaves it open whatever the rows are.
    pub(super) fn has(&self, values: &[Option<Key>]) -> Option<bool> {
        let whole: Option<Vec<Key>> = values.iter().cloned().collect();
        let is_open = match whole {
            Some(whole) if self.whole.contains(&whole) => return Some(true),
            Some(_) => self.partial.iter().any(|row| may_be(values, row)),
            None => self.len() > 0,
        };
        (!is_open).then_some(false)
    }

    /// How many rows there are.
    pub(super) fn len(&self) -> usize {
        self.whole.len() + self.partial.len()
    }
}
