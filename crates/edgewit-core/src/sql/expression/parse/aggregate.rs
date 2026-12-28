//! An aggregate call: `count(*)`, `avg(n + 1)`, `count(DISTINCT k) FILTER(WHERE n > 1)`, and PPL's `count()` and
//! `count(eval(n > 1))`.

use super::Reader;
use crate::sql::{
    expression::{
        Aggregate, Dialect, Expr, Function,
        aggregate::{Percent, TIME},
    },
    lexer::Token,
    parser::number,
};

impl Reader<'_> {
    /// The aggregate that the current token names, `None` where it names none.
    pub(super) fn aggregate(&mut self) -> Result<Option<Aggregate>, usize> {
        let Some(Token::Name(word)) = self.token() else {
            return Ok(None);
        };
        let Some((mut function, once)) = Function::named(word, self.dialect) else {
            return Ok(None);
        };
        let sql = self.dialect == Dialect::Sql;
        let is_called = matches!(self.after(1), Some(Token::Symbol("(")));
        if !is_called {
            // PPL's `stats count` counts the rows.
            let is_count = !sql && word.eq_ignore_ascii_case("count");
            self.at += usize::from(is_count);
            return Ok(is_count.then_some(Aggregate {
                function,
                argument: None,
                distinct: false,
                filter: None,
                time: None,
            }));
        }
        let is_median = word.eq_ignore_ascii_case("median");
        self.at += 2;
        let distinct = once || sql && self.take_word("DISTINCT");
        let mut filter = None;
        let counts = function == Function::Count && !distinct;
        let argument = if function == Function::RowNumber
            || counts && (sql && self.take_symbol("*") || !sql && self.is_end())
        {
            None
        } else if counts && !sql && self.is_word(0, "eval") {
            self.at += 1;
            self.symbol("(")?;
            filter = Some(self.expr()?);
            self.symbol(")")?;
            None
        } else {
            Some(self.expr()?)
        };
        if let Function::Percentile(percent) = &mut function
            && !is_median
        {
            self.symbol(",")?;
            let read = match self.token() {
                Some(Token::Number(text)) => number(text).and_then(|number| number.as_f64()),
                _ => None,
            };
            *percent = read.and_then(Percent::new).ok_or(self.at)?;
            self.at += 1;
        }
        let time = if matches!(function, Function::Earliest | Function::Latest) {
            Some(if self.take_symbol(",") {
                self.expr()?
            } else {
                Expr::Field(TIME.to_owned())
            })
        } else {
            None
        };
        self.symbol(")")?;
        if sql
            && self.is_word(0, "FILTER")
            && matches!(self.after(1), Some(Token::Symbol("(")))
            && self.is_word(2, "WHERE")
        {
            self.at += 3;
            filter = Some(self.expr()?);
            self.symbol(")")?;
        }
        Ok(Some(Aggregate {
            function,
            argument,
            distinct,
            filter,
            time,
        }))
    }

    fn is_end(&self) -> bool {
        matches!(self.token(), Some(Token::Symbol(")")))
    }
}

impl From<Aggregate> for Expr {
    fn from(aggregate: Aggregate) -> Self {
        Self::Aggregate(Box::new(aggregate))
    }
}
