//! Asking the index for the rows that can match (ADR 0331): once the tables before it are read, the values on their side of
//! an `=` are a condition of the next one. Without it, a join of ten rows with a large index would read all of that.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{Join, Rows, Schema};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    search::compile::is_in_range,
    sql::{
        SqlError,
        expression::{Expr, Key},
    },
};

/// The most values that an index is asked for. With more, its rows are read as they come.
const MOST: usize = 10_000;

impl Join {
    /// The conditions that the values of `rows`, the tables before it, are for the table `at` its place.
    pub(super) fn narrow(&self, at: usize, rows: &Rows) -> Result<Vec<Expr>, SqlError> {
        let read = &self.tables[at];
        let Schema::Index(_, indices) = &read.schema else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        if read.how.keeps_right() {
            return Ok(found);
        }
        for ((before, _), own) in read.keys.iter().zip(&read.own) {
            let Expr::Field(name) = own else {
                continue;
            };
            let mut values = BTreeMap::new();
            let mut is_known = true;
            for tuple in rows.tuples() {
                let read = |name: &str| rows.value(&self.places, tuple, name);
                let Some(key) = before.key(&self.context, &read)? else {
                    continue;
                };
                let Some(value) = sought(indices, name, &key) else {
                    is_known = false;
                    break;
                };
                if !value.is_null() {
                    values.insert(value.to_string(), value);
                }
                if values.len() > MOST {
                    is_known = false;
                    break;
                }
            }
            if is_known {
                let values = values.into_values().map(Expr::Literal).collect();
                found.push(Expr::In(Box::new(own.clone()), values));
            }
        }
        Ok(found)
    }
}

/// What finds the documents of `indices` whose field `name` is `value`, `NULL` where it can be in none; `None` where a
/// search may miss some.
fn sought(indices: &[Mappings], name: &str, value: &Key) -> Option<Value> {
    let mut found = Vec::new();
    for mappings in indices {
        // A search finds nothing by a masked field.
        let mappings = mappings.searched();
        let path = mappings.target(name);
        let field = fields::lookup(mappings, name).filter(|_| mappings.is_indexed(&path))?;
        found.push(match (field, value) {
            (FieldType::Keyword, Key::Text(text)) if !mappings.ignores(&path, text) => {
                Value::from(text.as_str())
            }
            (
                FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte,
                Key::Whole(whole),
            ) => {
                // A search for one that the field cannot have is a mistake.
                let is_in = is_in_range(field, num_traits::AsPrimitive::as_(*whole));
                is_in.then_some(*whole).into()
            }
            _ => return None,
        });
    }
    let first = found.pop().unwrap_or_default();
    found.iter().all(|other| *other == first).then_some(first)
}
