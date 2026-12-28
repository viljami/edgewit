//! How many rows a query needs of its index (ADR 0409): as few as its commands allow, else every one, page by page, each
//! page through the commands that take rows one by one.

use super::Plan;
use crate::{
    ppl::command::{Command, Kept, Width},
    sql::{dsl::MAX_ROWS, parser::Select},
};

/// A plan without groups, and how its hits are read.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub select: Select,
    /// Whether the hits are gone through page by page: one search does not have all.
    pub is_paged: bool,
    /// The commands that each page goes through.
    pub each: Vec<Command>,
    /// How many rows are needed after them, `None` for all.
    pub most: Option<u64>,
    /// The commands on all of these rows.
    pub rest: Vec<Command>,
}

/// Whether `command` makes the same of a row whatever the others are.
fn is_by_row(command: &Command) -> bool {
    match command {
        Command::Totals(totals) => !totals.column,
        // Only a field of times needs no other option, and it refuses the others.
        Command::Bin(bin) => matches!(bin.width, Width::Span(_)),
        Command::Patterns(patterns) => !patterns.is_brain && !patterns.is_grouped,
        Command::Where(_)
        | Command::Regex { .. }
        | Command::Fields { .. }
        | Command::Rename(_)
        | Command::Eval(_)
        | Command::Convert(_)
        | Command::Spath { .. }
        | Command::Foreach(_)
        | Command::Parse { .. }
        | Command::Rex(_)
        | Command::Replace { .. }
        | Command::Fillnull(_)
        | Command::Flatten { .. }
        | Command::Expand { .. }
        | Command::Lines(_) => true,
        _ => false,
    }
}

/// Whether `command` drops rows, or makes several of one, by what is in them.
fn is_filter(command: &Command) -> bool {
    matches!(
        command,
        Command::Where(_) | Command::Regex { .. } | Command::Expand { .. }
    )
}

/// How many of the first rows `commands` need for the first `most` that come out.
#[must_use]
pub fn needed(commands: &[Command], most: Option<u64>) -> Option<u64> {
    commands.iter().rfold(most, |most, command| match command {
        Command::Head { count, from } => {
            let kept = most.map_or(*count, |most| most.min(*count));
            Some(kept.saturating_add(*from))
        }
        Command::Append(_)
        | Command::AppendColumns { .. }
        | Command::Union { .. }
        | Command::Lookup(_)
        // A row counts those before it alone.
        | Command::Streamstats(_) => most,
        Command::Join(join) if join.kept == Kept::Left => most,
        Command::Graph(graph) if !graph.is_batch => most,
        command if is_by_row(command) && !is_filter(command) => most,
        _ => None,
    })
}

impl Plan {
    /// How to read the rows for the first `most` of the answer, `None` for all.
    #[must_use]
    pub fn reading(self, most: Option<u64>) -> Reading {
        let Self {
            mut select,
            mut rest,
        } = self;
        let last = select
            .limit
            .map(|limit| limit.saturating_add(select.offset));
        if last.is_some_and(|last| last > MAX_ROWS) {
            // More than a search answers.
            let count = select.limit.take().unwrap_or(u64::MAX);
            let from = std::mem::take(&mut select.offset);
            rest.insert(0, Command::Head { count, from });
        }
        let by_row = rest.iter().take_while(|command| is_by_row(command)).count();
        let mut after = rest.split_off(by_row);
        let end = most;
        let mut most = needed(&after, end);
        let mut is_paged = false;
        if select.limit.is_none() {
            match most.filter(|most| *most <= MAX_ROWS) {
                Some(most) if !rest.iter().any(is_filter) => select.limit = Some(most),
                _ => is_paged = true,
            }
        }
        if is_paged && !select.order.is_empty() {
            // Rows know their place in an order only among all.
            after = rest.drain(..).chain(after).collect();
            most = needed(&after, end);
        }
        Reading {
            select,
            is_paged,
            each: rest,
            most,
            rest: after,
        }
    }
}

#[cfg(test)]
mod tests;
