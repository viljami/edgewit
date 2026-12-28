//! `RANK() OVER (PARTITION BY k ORDER BY n DESC)`, and an aggregate in the place of `RANK()`.

use super::Reader;
use crate::sql::{
    expression::{Aggregate, By, Expr, Window, window::Over},
    lexer::Token,
};

impl Reader<'_> {
    /// The window function without an argument that `word`, the current token, starts; `None` where it starts none.
    pub(super) fn ranking(&mut self, word: &str) -> Result<Option<Expr>, usize> {
        let is_empty = matches!(self.after(1), Some(Token::Symbol("(")))
            && matches!(self.after(2), Some(Token::Symbol(")")));
        let Some(function) = Over::ranking(word).filter(|_| is_empty && self.is_over(3)) else {
            return Ok(None);
        };
        self.at += 3;
        self.over(function).map(Some)
    }

    /// `aggregate`, which was read last, of the groups or `OVER` a window.
    pub(super) fn of_rows(&mut self, aggregate: Aggregate) -> Result<Expr, usize> {
        if self.is_over(0) {
            self.over(Over::Aggregate(aggregate))
        } else {
            Ok(aggregate.into())
        }
    }

    /// Whether `OVER (` comes `ahead` places after the current token.
    fn is_over(&self, ahead: usize) -> bool {
        self.is_word(ahead, "OVER") && matches!(self.after(ahead + 1), Some(Token::Symbol("(")))
    }

    fn over(&mut self, function: Over) -> Result<Expr, usize> {
        self.at += 2;
        let partition = if self.take_word("PARTITION") {
            self.word("BY")?;
            self.each(Self::expr)?
        } else {
            Vec::new()
        };
        let order = if self.take_word("ORDER") {
            self.word("BY")?;
            self.each(Self::by)?
        } else {
            Vec::new()
        };
        self.symbol(")")?;
        Ok(Expr::Window(Box::new(Window {
            function,
            partition,
            order,
        })))
    }

    /// One or more of what `item` reads, separated by commas.
    fn each<T>(&mut self, item: impl Fn(&mut Self) -> Result<T, usize>) -> Result<Vec<T>, usize> {
        let mut items = vec![item(self)?];
        while self.take_symbol(",") {
            items.push(item(self)?);
        }
        Ok(items)
    }

    fn by(&mut self) -> Result<By, usize> {
        let expr = self.expr()?;
        let ascending = !self.take_word("DESC");
        if ascending {
            self.take_word("ASC");
        }
        let mut nulls_first = ascending;
        if self.take_word("NULLS") {
            nulls_first = self.take_word("FIRST");
            if !nulls_first {
                self.word("LAST")?;
            }
        }
        Ok(By {
            expr,
            ascending,
            nulls_first,
        })
    }
}
