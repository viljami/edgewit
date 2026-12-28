//! `eventstats` and `streamstats` (ADR 0408, ADR 0414): the aggregates of a group, or of a row and those before it, beside
//! each row.

use std::collections::HashMap;

use serde_json::Value;

use super::{Table, beside::reader};
use crate::{
    ppl::{command::Stream, refused},
    sql::{
        SqlError,
        expression::{Context, Dialect, Expr, Function},
        grouped::{Grouping, Groups},
        parser::Select,
        rows::check_condition,
    },
};

/// How many columns of `select` are aggregates; the groups' come after them.
///
/// # Errors
///
/// An aggregate that no row has beside its own values.
fn wanted(select: &Select) -> Result<usize, SqlError> {
    let columns = select.columns.named();
    let wanted = columns.len() - select.group.len();
    for column in &columns[..wanted] {
        if let Expr::Aggregate(aggregate) = column.item.expr()
            && !aggregate.function.is_of_window()
        {
            let name = column.item.name().split('(').next().unwrap_or_default();
            return Err(refused(
                "CalciteUnsupportedException",
                format!("Unexpected window function: {}", name.to_lowercase()),
            ));
        }
    }
    Ok(wanted)
}

impl Table {
    fn grouping(&self, select: &Select) -> Result<Grouping, SqlError> {
        let field = |name: &str| self.field(name).map(|found| found.kind);
        Ok(Grouping::new(select, &[], Dialect::Ppl, &field)?.of_rows())
    }

    /// Each row with the values of the group that `select` puts it in.
    pub(super) fn eventstats(mut self, select: &Select) -> Result<Self, SqlError> {
        let context = Context::new(Dialect::Ppl);
        let wanted = wanted(select)?;
        let columns = select.columns.named();
        let keys = columns[wanted..]
            .iter()
            .map(|column| self.bound(&column.item.expr()))
            .collect::<Result<Vec<_>, _>>()?;
        let grouping = self.grouping(select)?;
        let mut groups = Groups::default();
        for row in &self.rows {
            grouping.add(&mut groups, &context, &reader(row))?;
        }
        let mut values: HashMap<String, Vec<Value>> = HashMap::new();
        for mut row in grouping.rows(groups, &context)? {
            let key = Value::from(row.split_off(wanted)).to_string();
            for (value, column) in row.iter_mut().zip(columns) {
                // Its rows are in no order, and each is the first one.
                if let Expr::Aggregate(aggregate) = column.item.expr()
                    && aggregate.function == Function::RowNumber
                {
                    *value = 1.into();
                }
            }
            values.insert(key, row);
        }
        let mut added: Vec<Vec<Value>> = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            let key = keys
                .iter()
                .map(|key| key.evaluate(&context, &reader(row)))
                .collect::<Result<Vec<_>, _>>()?;
            // Without `bucket_nullable`, a row without a key is in no group.
            let found = values.get(&Value::from(key).to_string()).cloned();
            added.push(found.unwrap_or_else(|| vec![Value::Null; wanted]));
        }
        self.add_all(grouping, wanted, added);
        Ok(self)
    }

    /// Each row with the values of the rows up to it.
    pub(super) fn streamstats(mut self, stream: &Stream) -> Result<Self, SqlError> {
        let wanted = wanted(&stream.select)?;
        let grouping = self.grouping(&stream.select)?;
        let context = Context::new(Dialect::Ppl);
        let parts = self.parts(stream, &context)?;
        let rows = (self.rows.as_slice(), parts.as_deref());
        let added = grouping.running(rows, stream.frame, (wanted, &context))?;
        self.add_all(grouping, wanted, added);
        Ok(self)
    }

    /// The first `count` columns of `grouping`, with the values `added` to each row.
    fn add_all(&mut self, grouping: Grouping, count: usize, added: Vec<Vec<Value>>) {
        let mut added: Vec<_> = added.into_iter().map(Vec::into_iter).collect();
        for shown in grouping.columns.into_iter().take(count) {
            let values = added
                .iter_mut()
                .map(|row| row.next().unwrap_or_default())
                .collect();
            self.add(&shown.alias.unwrap_or(shown.name), shown.kind, values);
        }
    }

    /// The part that each row is in, where `stream` starts anew at some rows.
    fn parts(&self, stream: &Stream, context: &Context) -> Result<Option<Vec<usize>>, SqlError> {
        if stream.before.is_none() && stream.after.is_none() {
            return Ok(None);
        }
        let bound = |condition: &Option<Expr>| {
            let bound = condition.as_ref().map(|condition| {
                let bound = self.bound(condition)?;
                check_condition(condition, &bound)?;
                Ok::<_, SqlError>(bound)
            });
            bound.transpose()
        };
        let (before, after) = (bound(&stream.before)?, bound(&stream.after)?);
        let mut part = 0;
        let mut parts = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            if let Some(before) = &before {
                part += usize::from(before.is_met(context, &reader(row))?);
            }
            parts.push(part);
            if let Some(after) = &after {
                part += usize::from(after.is_met(context, &reader(row))?);
            }
        }
        Ok(Some(parts))
    }
}

#[cfg(test)]
mod tests;
