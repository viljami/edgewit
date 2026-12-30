//! What of a PPL query runs as the search (ADR 0048, ADR 0239): up to a `stats` that the search can count, as a grouped
//! SQL statement; else the source's condition and the `where` commands right after it, a `sort` and a `head`. The
//! commands after that run on the rows ([`super::table`]).

pub use reading::{Reading, needed};
use scope::Scope;

use super::{
    command::{Command, named::renamed},
    field_not_found,
    parser::Query,
    terms::condition,
};
use crate::{
    mapping::Mappings,
    sql::{
        SqlError,
        expression::{Expr, Join},
        parser::Select,
        rows,
    },
};

mod reading;
mod scope;

/// The search's statement, and the commands left for the rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub select: Select,
    pub rest: Vec<Command>,
}

/// `query` on an index with `mappings`: what it searches for as a condition, and the names of its fields without the index or the alias that may stand before them.
/// After the first command that brings rows of another search, the table knows them.
#[must_use]
pub fn unqualified(mut query: Query, mappings: &Mappings) -> Query {
    let tables = [query.alias.clone(), Some(query.index.clone())];
    let known = |name: &str| {
        let mut tables = tables.iter().flatten();
        let own = tables.find_map(|table| name.strip_prefix(table)?.strip_prefix('.'))?;
        let is_own = rows::known(name, mappings).is_none() && rows::known(own, mappings).is_some();
        is_own.then(|| own.to_owned())
    };
    let mut terms = std::mem::take(&mut query.terms);
    for term in &mut terms {
        term.rename(&known);
    }
    let searched = condition(&terms, mappings);
    query.filter = searched.or_else(|| query.filter.map(|filter| renamed(&filter, &known)));
    let own = query.commands.iter().take_while(|command| {
        command.searches().is_empty() && !matches!(command, Command::AppendPipe(_))
    });
    let own = own.count();
    for command in &mut query.commands[..own] {
        *command = command.clone().known(&known);
    }
    query
}

/// Splits `query` into its search and the rest.
///
/// # Errors
///
/// A field that is gone before a `stats` that names it.
pub fn plan(query: &Query) -> Result<Plan, SqlError> {
    if let Some(counted) = counted(query)? {
        return Ok(counted);
    }
    let (mut filter, commands) = searched(query);
    let mut commands = commands.iter().peekable();
    while let Some(Command::Where(condition)) = commands.peek() {
        filter = Some(match filter {
            Some(before) => Expr::Join(Join::And, Box::new(before), Box::new(condition.clone())),
            None => condition.clone(),
        });
        commands.next();
    }
    let mut select = Select {
        index: query.index.clone(),
        filter,
        ..Select::default()
    };
    if let Some(Command::Sort(order)) = commands.peek()
        && order.iter().all(|by| matches!(by.expr, Expr::Field(_)))
    {
        select.order.clone_from(order);
        commands.next();
        while let Some(Command::Reverse) = commands.peek() {
            for by in &mut select.order {
                *by = by.reversed();
            }
            commands.next();
        }
    }
    if let Some(Command::Head { count, from }) = commands.peek() {
        select.limit = Some(*count);
        select.offset = *from;
        commands.next();
    }
    Ok(Plan {
        select,
        rest: commands.cloned().collect(),
    })
}

/// The condition of the source, and the commands, of `query`: with its full-text conditions among the former where nothing
/// but commands that a [`Scope`] follows, and a `sort`, is before them.
fn searched(query: &Query) -> (Option<Expr>, Vec<Command>) {
    let mut scope = Scope::default();
    scope.filter.clone_from(&query.filter);
    let mut left = Vec::new();
    let mut commands = query.commands.iter();
    for command in commands.by_ref() {
        if let Command::Where(condition) = command
            && condition.searches()
            && matches!(scope.follow(command), Ok(true))
        {
            continue;
        }
        left.push(command.clone());
        let filter = scope.filter.clone();
        let goes_on =
            matches!(command, Command::Sort(_)) || matches!(scope.follow(command), Ok(true));
        if !goes_on {
            break;
        }
        scope.filter = filter;
    }
    left.extend(commands.cloned());
    (scope.filter, left)
}

/// The plan of a query whose first `stats` the search can count: only commands that a [`Scope`] follows are before it.
fn counted(query: &Query) -> Result<Option<Plan>, SqlError> {
    let mut scope = Scope::default();
    scope.filter.clone_from(&query.filter);
    let Some(at) = query
        .commands
        .iter()
        .position(|command| matches!(command, Command::Stats(_)))
    else {
        return Ok(None);
    };
    for command in &query.commands[..at] {
        if !scope.follow(command)? {
            return Ok(None);
        }
    }
    let Command::Stats(stats) = &query.commands[at] else {
        return Ok(None);
    };
    Ok(Some(Plan {
        select: Select {
            index: query.index.clone(),
            ..scope.select(stats)?
        },
        rest: query.commands[at + 1..].to_vec(),
    }))
}

/// Checks that an index with `mappings` has the fields that the search's statement names.
///
/// # Errors
///
/// `Field [x] not found.` for a field the index does not have.
pub fn check(select: &Select, mappings: &Mappings) -> Result<(), SqlError> {
    let mut named = Vec::new();
    for column in select.columns.named() {
        column.item.expr().fields(&mut named);
    }
    let order = select.order.iter().map(|order| &order.expr);
    let having = select.having.iter();
    for expr in select
        .filter
        .iter()
        .chain(&select.group)
        .chain(having)
        .chain(order)
    {
        expr.fields(&mut named);
    }
    match named
        .iter()
        .find(|name| rows::known(name, mappings).is_none())
    {
        Some(missing) => {
            let mut aggregates = Vec::new();
            for column in select.columns.named() {
                column.item.expr().aggregates(&mut aggregates);
            }
            let unnamed = aggregates.iter().find_map(|call| call.unnamed(missing));
            Err(unnamed.unwrap_or_else(|| field_not_found(missing)))
        }
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
