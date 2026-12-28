//! The expressions that PPL's functions of lists are given: `x -> x + 1`, `(acc, x) -> acc + x`.

use super::Reader;
use crate::sql::{expression::Expr, lexer::Token};

impl Reader<'_> {
    /// Arguments up to the closing `)`, of which some may be `x -> ...`.
    pub(super) fn with_lambdas(&mut self) -> Result<Vec<Expr>, usize> {
        let mut args = Vec::new();
        if self.take_symbol(")") {
            return Ok(args);
        }
        loop {
            let arg = match self.lambda()? {
                Some(lambda) => lambda,
                None => self.expr()?,
            };
            args.push(arg);
            if !self.take_symbol(",") {
                self.symbol(")")?;
                return Ok(args);
            }
        }
    }

    /// `mvmap(l, l * 10)`, after its `(`: `transform(l, l -> l * 10)`. The list is a field, or a function of one.
    pub(super) fn mvmap(&mut self, name: String) -> Result<Expr, usize> {
        let at = self.at;
        let list = self.expr()?;
        let mut names = Vec::new();
        list.fields(&mut names);
        let field = names.into_iter().next().ok_or(at)?;
        self.symbol(",")?;
        let body = self.expr()?;
        self.symbol(")")?;
        let body = Expr::Lambda(vec![field], Box::new(body));
        Ok(Expr::Call(name, vec![list, body]))
    }

    /// `x -> ...` or `(x, y) -> ...`, where one starts here.
    fn lambda(&mut self) -> Result<Option<Expr>, usize> {
        let mut names = Vec::new();
        let mut ahead = 0;
        if let Some(Token::Name(name)) = self.token() {
            names.push(name.clone());
            ahead = 1;
        } else if self.is_symbol(0, "(") {
            while let Some(Token::Name(name)) = self.after(ahead + 1) {
                names.push(name.clone());
                ahead += 2;
                if !self.is_symbol(ahead, ",") {
                    break;
                }
            }
            if names.is_empty() || !self.is_symbol(ahead, ")") {
                return Ok(None);
            }
            ahead += 1;
        }
        if names.is_empty() || !self.is_symbol(ahead, "->") {
            return Ok(None);
        }
        self.at += ahead + 1;
        Ok(Some(Expr::Lambda(names, Box::new(self.expr()?))))
    }

    fn is_symbol(&self, ahead: usize, symbol: &str) -> bool {
        matches!(self.after(ahead), Some(Token::Symbol(found)) if *found == symbol)
    }
}

#[cfg(test)]
mod tests;
