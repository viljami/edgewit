//! What is written with words of its own: literals, `CASE`, `CAST(... AS ...)`, `INTERVAL ... unit`,
//! `EXTRACT(part FROM ...)`, `POSITION(... IN ...)`, and functions given a unit of time or a type as a word.

use serde_json::Value;

use super::Reader;
use crate::sql::{
    expression::{Case, Dialect, Expr, Unit},
    lexer::Token,
};

impl Reader<'_> {
    /// The expression `word`, the current token, starts, or `None` where it is a field's or a function's name.
    pub(super) fn special(&mut self, word: &str) -> Result<Option<Expr>, usize> {
        let sql = self.dialect == Dialect::Sql;
        let name = word.to_ascii_lowercase();
        let called = matches!(self.after(1), Some(Token::Symbol("(")));
        let literal = match name.as_str() {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            "null" if sql => Some(Value::Null),
            _ => None,
        };
        if let Some(value) = literal {
            self.at += 1;
            return Ok(Some(Expr::Literal(value)));
        }
        match name.as_str() {
            "date" | "time" | "timestamp" => {
                let Some(Token::Text(text)) = self.after(1) else {
                    return Ok(None);
                };
                let text = Expr::Literal(text.clone().into());
                self.at += 2;
                Ok(Some(Expr::Call(name, vec![text])))
            }
            "case" if sql && !matches!(self.after(1), None | Some(Token::Symbol("," | ")"))) => {
                self.at += 1;
                self.case().map(Some)
            }
            "case" if !sql && called => {
                self.at += 2;
                self.case_call().map(Some)
            }
            "interval" if self.counts() => {
                self.at += 1;
                let count = self.additive()?;
                let unit = self.name()?;
                let Some(unit) = Unit::named(&unit) else {
                    return Err(self.at - 1);
                };
                Ok(Some(Expr::Interval(Box::new(count), unit)))
            }
            _ if !called => Ok(None),
            "cast" => {
                self.at += 2;
                let inner = self.expr()?;
                self.word("AS")?;
                let target = self.name()?.to_ascii_lowercase();
                self.symbol(")")?;
                Ok(Some(Expr::Cast(Box::new(inner), target)))
            }
            "extract" => {
                self.at += 2;
                let part = self.name()?;
                self.word("FROM")?;
                let from = self.additive()?;
                self.symbol(")")?;
                Ok(Some(Expr::Call(
                    name,
                    vec![Expr::Literal(part.into()), from],
                )))
            }
            "position" => {
                self.at += 2;
                let part = self.additive()?;
                self.word("IN")?;
                let text = self.additive()?;
                self.symbol(")")?;
                Ok(Some(Expr::Call(name, vec![part, text])))
            }
            "timestampadd" | "timestampdiff" | "get_format" => {
                self.at += 2;
                let mut args = vec![Expr::Literal(self.name()?.into())];
                self.symbol(",")?;
                args.extend(self.arguments()?);
                Ok(Some(Expr::Call(name, args)))
            }
            _ => Ok(None),
        }
    }

    /// Whether what follows `INTERVAL` is a count and no end of the expression.
    fn counts(&self) -> bool {
        match self.after(1) {
            Some(Token::Name(word)) => !(self.reserved)(word),
            Some(Token::Symbol(symbol)) => matches!(*symbol, "(" | "-"),
            Some(_) => true,
            None => false,
        }
    }

    fn name(&mut self) -> Result<String, usize> {
        let Some(Token::Name(word)) = self.token() else {
            return Err(self.at);
        };
        let word = word.clone();
        self.at += 1;
        Ok(word)
    }

    /// `[operand] WHEN ... THEN ... [ELSE ...] END`.
    fn case(&mut self) -> Result<Expr, usize> {
        let operand = if self.is_word(0, "WHEN") {
            None
        } else {
            Some(self.expr()?)
        };
        let mut whens = Vec::new();
        while self.take_word("WHEN") {
            let when = self.expr()?;
            self.word("THEN")?;
            whens.push((when, self.expr()?));
        }
        if whens.is_empty() {
            return Err(self.at);
        }
        let otherwise = if self.take_word("ELSE") {
            Some(self.expr()?)
        } else {
            None
        };
        self.word("END")?;
        Ok(Expr::Case(Box::new(Case {
            operand,
            whens,
            otherwise,
        })))
    }

    /// PPL's `case(condition, value, ... [else otherwise])`, after its `(`.
    fn case_call(&mut self) -> Result<Expr, usize> {
        let mut whens = Vec::new();
        let mut otherwise = None;
        loop {
            let when = self.expr()?;
            self.symbol(",")?;
            whens.push((when, self.expr()?));
            if self.take_word("ELSE") {
                otherwise = Some(self.expr()?);
            }
            if otherwise.is_some() || !self.take_symbol(",") {
                self.symbol(")")?;
                return Ok(Expr::Case(Box::new(Case {
                    operand: None,
                    whens,
                    otherwise,
                })));
            }
        }
    }
}
