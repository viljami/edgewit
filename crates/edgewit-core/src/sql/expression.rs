//! Expressions (ADR 0050, ADR 0236): the computed columns of SQL and the values of PPL's `eval`. Fields, literals,
//! operators, `CASE`, `CAST`, the functions of [`signature`] and aggregates, with the types and values OpenSearch's SQL plugin
//! gives them. [`parse()`] reads an expression, [`bind()`] types it on an index, and [`Bound::evaluate`] gives its
//! value on a row.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/>

use serde_json::Value;

use super::parser::{Op, Select};
use crate::ppl::subsearch::Subsearch;

mod aggregate;
mod bind;
pub(super) mod conditions;
mod convert;
mod date_text;
mod dates;
mod eval;
mod finest;
pub mod full_text;
pub mod highlight;
mod instant;
mod json;
mod key;
mod lambda;
mod lists;
mod math;
mod moment;
mod numbers;
mod parse;
mod shown;
mod signature;
mod span;
mod tally;
mod text;
mod units;
mod value;
mod walk;
mod weeks;
mod window;
mod words;

pub use aggregate::{Aggregate, Call, Function};
pub use bind::{Bound, bind, bind_each};
pub use eval::Context;
pub use finest::finest_unit;
pub use instant::Instant;
pub(crate) use json::doc;
pub use key::Key;
pub(crate) use moment::millis;
pub(super) use moment::stamp;
pub(crate) use numbers::strftime;
pub use parse::{aggregate, parse};
pub use span::Step;
pub use tally::{Answer, Tally};
pub use units::Unit;
pub use window::{By, Over, Window};

/// The language an expression is written in: their types and errors differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sql,
    Ppl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

impl Arith {
    /// The operator as written.
    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Rem => "%",
        }
    }
}

/// What joins two conditions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    And,
    Or,
    Xor,
}

/// An expression as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Field(String),
    Literal(Value),
    Negate(Box<Expr>),
    Arith(Arith, Box<Expr>, Box<Expr>),
    Compare(Op, Box<Expr>, Box<Expr>),
    Join(Join, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    /// `a IN (b, ...)`.
    In(Box<Expr>, Vec<Expr>),
    /// `a BETWEEN low AND high`.
    Between(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `a LIKE pattern`.
    Like(Box<Expr>, Box<Expr>),
    /// `a REGEXP pattern`.
    Regexp(Box<Expr>, Box<Expr>),
    /// `a IS NULL`.
    IsNull(Box<Expr>),
    Case(Box<Case>),
    /// `CAST(a AS type)`, the type in lower case.
    Cast(Box<Expr>, String),
    /// `INTERVAL a unit`.
    Interval(Box<Expr>, Unit),
    /// A function by its lowercase name, and its arguments.
    Call(String, Vec<Expr>),
    /// `x -> a` or `(x, y) -> a`: what a function does with each value of a list, by the names of its parameters.
    Lambda(Vec<String>, Box<Expr>),
    /// `span(a, step)` of PPL: where the step that `a` is in starts.
    Span(Box<Expr>, Step),
    /// A full-text function: a query of the search.
    FullText(Box<full_text::FullText>),
    /// The parts of a field that the search finds.
    Highlight(Box<highlight::Highlight>),
    /// An aggregate of the rows of a group.
    Aggregate(Box<Aggregate>),
    /// A function `OVER` rows around this one.
    Window(Box<Window>),
    /// `(SELECT ...)`: the one value that it answers.
    Select(Box<Select>),
    /// `a IN (SELECT ...)`.
    InSelect(Box<Expr>, Box<Select>),
    /// `EXISTS (SELECT ...)`.
    Exists(Box<Select>),
    /// A search of PPL in brackets, and what is asked of it.
    Search(Box<Subsearch>),
}

/// `CASE [operand] WHEN condition THEN value ... [ELSE otherwise] END`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub operand: Option<Expr>,
    pub whens: Vec<(Expr, Expr)>,
    pub otherwise: Option<Expr>,
}

#[cfg(test)]
mod tests;
