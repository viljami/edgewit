//! What of a PPL query runs as the search (ADR 0048): the source's condition and the `where` commands right after
//! it; then either a `stats`, as a grouped SQL statement (ADR 0047), or a `sort` and a `head`. The commands after
//! that run on the rows ([`super::table`]).

use super::{
    field_not_found,
    parser::{Command, Query},
};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    sql::{
        SqlError, grouped,
        parser::{Column, Columns, Condition, Function, Item, Select},
        rows,
    },
};

/// The search's statement, and the commands left for the rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub select: Select,
    pub rest: Vec<Command>,
}

/// Splits `query` into its search and the rest.
#[must_use]
pub fn plan(query: &Query) -> Plan {
    let mut commands = query.commands.iter().peekable();
    let mut filter = query.filter.clone();
    while let Some(Command::Where(condition)) = commands.peek() {
        filter = Some(match filter {
            Some(before) => Condition::And(Box::new(before), Box::new(condition.clone())),
            None => condition.clone(),
        });
        commands.next();
    }
    let mut select = Select {
        columns: Columns::All,
        index: query.index.clone(),
        filter,
        group: Vec::new(),
        having: None,
        order: Vec::new(),
        limit: None,
        offset: 0,
    };
    if let Some(Command::Stats { aggregates, by }) = commands.peek() {
        let mut columns: Vec<Column> = aggregates
            .iter()
            .map(|(aggregate, alias)| Column {
                item: Item::Aggregate(aggregate.clone()),
                alias: alias.clone(),
            })
            .collect();
        columns.extend(by.iter().map(|field| Column {
            item: Item::Field(field.clone()),
            alias: None,
        }));
        select.columns = Columns::Named(columns);
        select.group.clone_from(by);
        commands.next();
    } else {
        if let Some(Command::Sort(order)) = commands.peek() {
            select.order.clone_from(order);
            commands.next();
        }
        if let Some(Command::Head { count, from }) = commands.peek() {
            select.limit = Some(*count);
            select.offset = *from;
            commands.next();
        }
    }
    Plan {
        select,
        rest: commands.cloned().collect(),
    }
}

/// The columns of the search's statement on an index with `mappings`, typed as PPL types them: a `sum` of `float`
/// values is a `double`.
///
/// # Errors
///
/// `Field [x] not found.` for a field the index does not have.
pub fn columns(select: &Select, mappings: &Mappings) -> Result<Vec<rows::Column>, SqlError> {
    let mut named = select.group.clone();
    if let Some(filter) = &select.filter {
        grouped::fields_of(filter, &mut named);
    }
    named.extend(select.order.iter().map(|order| order.field.clone()));
    let mut sums = Vec::new();
    if let Columns::Named(items) = &select.columns {
        for item in items {
            if let Item::Aggregate(aggregate) = &item.item {
                named.extend(aggregate.field.clone());
                sums.push(aggregate.function == Function::Sum);
            } else {
                sums.push(false);
            }
        }
    }
    if let Some(missing) = named
        .iter()
        .find(|name| fields::lookup(mappings, name).is_none())
    {
        return Err(field_not_found(missing));
    }
    let mut columns = rows::columns(select, mappings)?;
    for (column, sum) in columns.iter_mut().zip(sums) {
        if sum && matches!(column.kind, FieldType::Float | FieldType::HalfFloat) {
            column.kind = FieldType::Double;
        }
    }
    Ok(columns)
}

#[cfg(test)]
mod tests;
