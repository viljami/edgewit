//! `timewrap 1d [align=end|now] [series=relative|short|exact] [time_format="%Y"]` (ADR 0416).

use jiff::{Timestamp, civil::DateTime};
use serde_json::Value;

use super::{Command, Parser, searches::invalid};
use crate::{
    ppl::{command::Timewrap, illegal, refused},
    sql::{
        SqlError,
        expression::{Expr, Instant, Join, Unit},
        parser::Op,
    },
};

impl Parser {
    /// The command, whose name was read, after the commands `before`.
    pub(super) fn timewrap(&mut self, before: &[Command]) -> Result<Command, SqlError> {
        let (step, written) = self.step()?;
        let name = written.trim_start_matches(|sign: char| sign.is_ascii_digit() || sign == '.');
        let (Some(count), Some(unit)) = (step.size.as_i64(), step.unit) else {
            return Err(invalid(
                "SemanticCheckException",
                format!("Invalid timewrap span unit: {name}"),
            ));
        };
        if unit == Unit::Microsecond {
            return Err(refused(
                "SemanticCheckException",
                format!("Unsupported time unit in timewrap: {name}"),
            ));
        }
        if count < 1 {
            return Err(illegal("The span of timewrap must be longer than 0"));
        }
        let (mut is_short, mut is_to_now) = (false, false);
        loop {
            if self.option("align")? {
                is_to_now = self.one_of(&["now", "end"])? == 0;
            } else if self.option("series")? {
                is_short = self.one_of(&["relative", "short", "exact"])? > 0;
            } else if self.option("time_format")? {
                // OpenSearch reads it and has no use for it either.
                self.text()?;
            } else {
                break;
            }
        }
        Ok(Command::Timewrap(Timewrap {
            count,
            unit,
            is_short,
            reference: if is_to_now { None } else { end(before) },
        }))
    }

    /// The place among `words` of the next one.
    pub(super) fn one_of(&mut self, words: &[&str]) -> Result<usize, SqlError> {
        let found = words.iter().position(|word| self.take_keyword(word));
        found.ok_or_else(|| self.unexpected())
    }
}

/// The second that the first `where` with an end of the times ends at.
fn end(commands: &[Command]) -> Option<i64> {
    commands.iter().find_map(|command| match command {
        Command::Where(condition) => bound(condition),
        _ => None,
    })
}

/// The earliest end that `condition` sets for the times.
fn bound(condition: &Expr) -> Option<i64> {
    let is_time = |expr: &Expr| matches!(expr, Expr::Field(name) if name == "@timestamp" || name == "timestamp");
    match condition {
        Expr::Join(Join::And, left, right) => {
            [left, right].into_iter().filter_map(|of| bound(of)).min()
        }
        Expr::Compare(Op::Lt | Op::Le, left, right) if is_time(left) => second(right),
        Expr::Compare(Op::Gt | Op::Ge, left, right) if is_time(right) => second(left),
        _ => None,
    }
}

/// The second that a text writes as `2024-01-02 03:04:05` or `2024-01-02T03:04:05Z`.
fn second(expr: &Expr) -> Option<i64> {
    let Expr::Literal(Value::String(text)) = expr else {
        return None;
    };
    if let Ok(at) = text.parse::<Timestamp>() {
        return Some(at.as_second());
    }
    let at = DateTime::strptime("%Y-%m-%d %H:%M:%S", text).ok()?;
    Some(Instant::from(at).micros() / 1_000_000)
}

#[cfg(test)]
mod tests;
