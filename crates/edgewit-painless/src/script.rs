//! A script from its text to its result, with errors as OpenSearch reports them.

use crate::{
    check::{Checked, Context, check},
    fault::Fault,
    parser::parse,
    run::{Limits, run},
    value::Value,
};

/// How many letters around a mistake a compile error shows.
const AROUND: usize = 25;

/// A script that can run, as often as needed.
#[derive(Debug)]
pub struct Script {
    source: String,
    checked: Checked,
}

/// What went wrong with a script, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Whether the script could not be read; otherwise it stopped while it ran.
    pub is_compile: bool,
    pub fault: Fault,
    /// The part of the script around the mistake, and a line that points at it.
    pub stack: Vec<String>,
    pub position: Option<Position>,
}

/// A place in a script, in UTF-16 units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub offset: usize,
    pub start: usize,
    pub end: usize,
}

impl Script {
    /// Reads and checks `source` for `context`.
    ///
    /// # Errors
    ///
    /// What cannot be read, or what does not fit.
    pub fn new(source: &str, context: &Context) -> Result<Self, Box<Report>> {
        let checked = parse(source).and_then(|script| check(&script, context));
        let checked = checked.map_err(|fault| Box::new(unread(source, fault)))?;
        Ok(Self {
            source: source.to_owned(),
            checked,
        })
    }

    /// Whether the script looks at the variable at `at` of its context.
    #[must_use]
    pub fn uses(&self, at: usize) -> bool {
        self.checked.uses.get(at).is_some_and(|uses| *uses)
    }

    /// Runs the script with the values of the variables of its context.
    ///
    /// # Errors
    ///
    /// What it throws, or the limit that it reaches.
    pub fn run(&self, given: Vec<Value>, limits: &Limits<'_>) -> Result<Value, Box<Report>> {
        run(&self.checked, given, limits).map_err(|fault| Box::new(self.stopped(fault)))
    }

    /// A runtime error: the statement around it.
    fn stopped(&self, fault: Fault) -> Report {
        let position = fault.at.map(|at| {
            let starts = &self.checked.starts;
            let next = starts.partition_point(|start| *start <= at);
            let start = next.checked_sub(1).map_or(0, |before| starts[before]);
            let end = starts.get(next).copied().unwrap_or(self.source.len());
            (at, start, end)
        });
        let stack = position.map_or_else(Vec::new, |(at, start, end)| {
            let before = units(&self.source[start..at]);
            vec![self.source[start..end].to_owned(), pointer(before)]
        });
        Report {
            is_compile: false,
            stack,
            position: position.map(|place| in_units(&self.source, place)),
            fault,
        }
    }
}

/// A compile error: up to 25 letters on each side.
fn unread(source: &str, fault: Fault) -> Report {
    let place = fault.at.map(|at| {
        let at = at.min(source.len());
        let start = source[..at].char_indices().rev().take(AROUND).last();
        let end = source[at..].char_indices().nth(AROUND);
        let start = start.map_or(at, |(start, _)| start);
        (at, start, end.map_or(source.len(), |(end, _)| at + end))
    });
    let stack = place.map_or_else(Vec::new, |(at, start, end)| {
        let (before, after) = (
            if start > 0 { "... " } else { "" },
            if end < source.len() { " ..." } else { "" },
        );
        let snippet = format!("{before}{}{after}", &source[start..end]);
        vec![snippet, pointer(before.len() + units(&source[start..at]))]
    });
    Report {
        is_compile: true,
        fault,
        stack,
        position: place.map(|place| in_units(source, place)),
    }
}

fn pointer(before: usize) -> String {
    format!("{}^---- HERE", " ".repeat(before))
}

fn units(of: &str) -> usize {
    of.encode_utf16().count()
}

fn in_units(source: &str, (at, start, end): (usize, usize, usize)) -> Position {
    Position {
        offset: units(&source[..at]),
        start: units(&source[..start]),
        end: units(&source[..end]),
    }
}
