//! Expressions (ADR 0050, ADR 0236): the computed columns of SQL and the values of PPL's `eval`. Fields, literals,
//! operators, `CASE`, `CAST` and the functions of [`signature`], with the types and values OpenSearch's SQL plugin
//! gives them. [`parse()`] reads an expression, [`bind()`] types it on an index, and [`Bound::evaluate`] gives its
//! value on a row.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/>

use serde_json::Value;

use super::parser::Op;

mod bind;
mod conditions;
mod convert;
mod date_text;
mod dates;
mod eval;
mod math;
mod moment;
mod parse;
mod signature;
mod text;
mod units;
mod value;
mod weeks;

pub use bind::{Bound, bind};
pub use eval::Context;
pub(super) use moment::stamp;
pub use parse::parse;
pub use units::Unit;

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
}

/// `CASE [operand] WHEN condition THEN value ... [ELSE otherwise] END`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub operand: Option<Expr>,
    pub whens: Vec<(Expr, Expr)>,
    pub otherwise: Option<Expr>,
}

impl Expr {
    /// The expressions right under this one, in the order written.
    fn inner(&self) -> Vec<&Self> {
        match self {
            Self::Field(_) | Self::Literal(_) => Vec::new(),
            Self::Negate(inner)
            | Self::Not(inner)
            | Self::IsNull(inner)
            | Self::Cast(inner, _)
            | Self::Interval(inner, _) => vec![inner],
            Self::Arith(_, left, right)
            | Self::Compare(_, left, right)
            | Self::Join(_, left, right)
            | Self::Like(left, right)
            | Self::Regexp(left, right) => vec![left, right],
            Self::Between(value, low, high) => vec![value, low, high],
            Self::In(value, list) => std::iter::once(&**value).chain(list).collect(),
            Self::Case(case) => {
                let whens = case.whens.iter().flat_map(|(when, then)| [when, then]);
                case.operand
                    .iter()
                    .chain(whens)
                    .chain(&case.otherwise)
                    .collect()
            }
            Self::Call(_, args) => args.iter().collect(),
        }
    }

    /// Adds the fields the expression reads to `names`.
    pub fn fields(&self, names: &mut Vec<String>) {
        if let Self::Field(name) = self {
            names.push(name.clone());
        }
        for inner in self.inner() {
            inner.fields(names);
        }
    }
}

#[cfg(test)]
mod tests;
