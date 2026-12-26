//! What a `SELECT` reads (ADR 0331): an index expression or a `SELECT` in parentheses, several of them with commas or
//! `JOIN ... ON` between them.

use super::{Parser, Select, Token, is_reserved};
use crate::sql::{SqlError, expression::Expr};

/// One of the tables that a statement joins, or a `SELECT` that it reads on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub source: Source,
    /// What its fields are named by: its alias, or the index expression.
    pub name: String,
    /// What the answer names its fields by: its alias, or as OpenSearch does the index with its place (`logs_0`).
    pub shown: String,
    /// How it joins the tables before it.
    pub how: How,
    /// The condition of its `ON`; without one it joins every row.
    pub on: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// An index expression.
    Index(String),
    Select(Box<Select>),
}

/// Which rows without a match a join keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Inner,
    /// Those before the join.
    Left,
    /// Those of the table that joins.
    Right,
    Full,
}

impl How {
    /// Whether the rows before the join stay without a match.
    #[must_use]
    pub fn keeps_left(self) -> bool {
        matches!(self, Self::Left | Self::Full)
    }

    /// Whether the rows of the table that joins stay without a match.
    #[must_use]
    pub fn keeps_right(self) -> bool {
        matches!(self, Self::Right | Self::Full)
    }
}

impl Table {
    /// The documents of `index`, on their own.
    pub(super) fn of_index(index: String) -> Self {
        Self {
            name: index.clone(),
            shown: index.clone(),
            source: Source::Index(index),
            how: How::Inner,
            on: None,
        }
    }
}

/// The words of each join.
const JOINS: &[(&[&str], How)] = &[
    (&["JOIN"], How::Inner),
    (&["INNER", "JOIN"], How::Inner),
    (&["CROSS", "JOIN"], How::Inner),
    (&["LEFT", "JOIN"], How::Left),
    (&["LEFT", "OUTER", "JOIN"], How::Left),
    (&["RIGHT", "JOIN"], How::Right),
    (&["RIGHT", "OUTER", "JOIN"], How::Right),
    (&["FULL", "JOIN"], How::Full),
    (&["FULL", "OUTER", "JOIN"], How::Full),
];

impl Parser<'_> {
    /// The tables after a `FROM`.
    pub(super) fn tables(&mut self) -> Result<Vec<Table>, SqlError> {
        let mut tables = vec![self.table(How::Inner, 0)?];
        loop {
            let at = tables.len();
            if self.take_symbol(",") {
                tables.push(self.table(How::Inner, at)?);
                continue;
            }
            let Some((words, how)) = self.join() else {
                break;
            };
            self.at += words.len();
            let mut table = self.table(how, at)?;
            if self.take_keyword("ON") {
                table.on = Some(self.condition()?);
            }
            tables.push(table);
        }
        if tables.len() > 1 && tables.iter().any(|table| table.name.is_empty()) {
            return Err(SqlError::semantic(
                "Every subquery that is joined must have an alias",
            ));
        }
        Ok(tables)
    }

    /// One table, the one `at` its place among them.
    fn table(&mut self, how: How, at: usize) -> Result<Table, SqlError> {
        let source = if self.take_symbol("(") {
            let Some((Token::Select(select), _)) = self.tokens.get(self.at) else {
                return Err(self.unexpected());
            };
            let source = Source::Select(select.clone());
            self.at += 1;
            if !self.take_symbol(")") {
                return Err(self.unexpected());
            }
            source
        } else {
            if self.starts(&["ON"]) {
                return Err(self.unexpected());
            }
            Source::Index(self.name()?)
        };
        let alias = if self.is_table_alias() {
            Some(self.name()?)
        } else {
            None
        };
        let (name, shown) = match (alias, &source) {
            (Some(alias), _) => (alias.clone(), alias),
            (None, Source::Index(index)) => (index.clone(), format!("{index}_{at}")),
            (None, Source::Select(_)) => (String::new(), String::new()),
        };
        Ok(Table {
            source,
            name,
            shown,
            how,
            on: None,
        })
    }

    /// Whether an alias comes next, and not what joins the next table.
    fn is_table_alias(&mut self) -> bool {
        let joins = self.join().is_some()
            || self.starts(&["ON"])
            || self.starts(&["USING"])
            || self.starts(&["NATURAL"]);
        !joins && self.is_alias()
    }

    /// The join that starts here, with its words.
    fn join(&self) -> Option<(&'static [&'static str], How)> {
        JOINS.iter().find(|(words, _)| self.starts(words)).copied()
    }

    fn starts(&self, words: &[&str]) -> bool {
        words.iter().zip(self.at..).all(|(word, at)| {
            matches!(self.tokens.get(at), Some((Token::Name(found), _)) if found.eq_ignore_ascii_case(word))
        })
    }

    /// Where the `FROM` of the statement is that starts here: one in parentheses is of a function
    /// (`EXTRACT(DAY FROM ts)`).
    pub(super) fn from(&self) -> Option<usize> {
        let mut depth = 0_usize;
        let found = self.tokens[self.at..].iter().position(|(token, _)| {
            match token {
                Token::Symbol("(") => depth += 1,
                Token::Symbol(")") => depth = depth.saturating_sub(1),
                Token::Name(word) => return depth == 0 && word.eq_ignore_ascii_case("FROM"),
                _ => {}
            }
            false
        });
        found.map(|found| found + self.at)
    }

    /// The names that stand before the fields of the one index or `SELECT` in `tables`: its alias, and the index itself.
    pub(super) fn prefixes(tables: &[Table]) -> Vec<String> {
        let [table] = tables else {
            return Vec::new();
        };
        let index = match &table.source {
            Source::Index(index) => index.as_str(),
            Source::Select(_) => "",
        };
        [index, table.name.as_str()]
            .into_iter()
            .filter(|name| !name.is_empty() && !is_reserved(name))
            .map(|name| format!("{name}."))
            .collect()
    }
}

#[cfg(test)]
mod tests;
