//! The commands that name columns, with `*` for any part of a name, and order rows: `fields`, `table`, `rename` and `sort`
//! (ADR 0408).

use super::{Command, Parser};
use crate::sql::{SqlError, expression::Expr, lexer::Token, parser::Order};

impl Parser {
    /// `[+|-] a, b c*`: names after commas or spaces.
    pub(super) fn fields(&mut self) -> Result<Command, SqlError> {
        let exclude = self.take_symbol("-");
        if !exclude {
            self.take_symbol("+");
        }
        Ok(Command::Fields {
            exclude,
            names: self.spaced(Self::pattern)?,
        })
    }

    /// `a as b, c* as d*`, the comma as you like.
    pub(super) fn rename(&mut self) -> Result<Command, SqlError> {
        let pairs = self.spaced(|parser| {
            let from = parser.pattern()?;
            parser.keyword("as")?;
            Ok((from, parser.pattern()?))
        })?;
        Ok(Command::Rename(pairs))
    }

    /// `[count] [+|-] a, b`, or `a [asc|desc], b`; a count of 0 keeps every row.
    pub(super) fn sort(&mut self) -> Result<Command, SqlError> {
        if let Some((Token::Number(text), _)) = self.tokens.get(self.at) {
            text.parse::<i64>().map_err(|_| self.unexpected())?;
            self.at += 1;
        }
        let (mut before, mut after) = (false, false);
        let mut order = Vec::new();
        loop {
            let (found, is_before, is_after) = self.order()?;
            order.push(found);
            before |= is_before;
            after |= is_after;
            if !self.take_symbol(",") {
                break;
            }
        }
        if before && after {
            return Err(SqlError {
                reason: "Invalid Query".to_owned(),
                ..super::super::refused(
                    "SemanticCheckException",
                    "Cannot mix prefix (+/-) and suffix (asc/desc) sort direction syntax in the same command.",
                )
            });
        }
        Ok(Command::Sort(order))
    }

    /// How many rows the `sort` that comes next keeps, where it says so.
    pub(super) fn kept_by_sort(&self) -> Option<u64> {
        match self.tokens.get(self.at..)? {
            [(Token::Name(word), _), (Token::Number(count), _), ..]
                if word.eq_ignore_ascii_case("sort") =>
            {
                count.parse().ok().filter(|count| *count > 0)
            }
            _ => None,
        }
    }

    /// `[+|-] a`, `a [asc|desc]` or `num(a)`, and whether its direction stands before or after it. Rows without a value come
    /// first ascending and last descending.
    pub(super) fn order(&mut self) -> Result<(Order, bool, bool), SqlError> {
        let descends = self.take_symbol("-");
        let before = descends || self.take_symbol("+");
        let start = self.at;
        let name = self.name()?;
        let (field, expr) = if self.peek_symbol("(") {
            self.sorted_as(&name, start)?
        } else {
            (name.clone(), Expr::Field(name))
        };
        let down = !before && (self.take_keyword("desc") || self.take_keyword("d"));
        let up = !before && !down && (self.take_keyword("asc") || self.take_keyword("a"));
        let ascending = !(descends || down);
        let order = Order {
            field,
            expr,
            ascending,
            nulls_first: ascending,
        };
        Ok((order, before, up || down))
    }

    /// `auto(a)`, `num(a)`, `str(a)` or `ip(a)`: the order of the values as they are, as numbers, as texts or as addresses.
    fn sorted_as(&mut self, function: &str, start: usize) -> Result<(String, Expr), SqlError> {
        let kind = match function.to_ascii_lowercase().as_str() {
            "auto" => None,
            "num" => Some("double"),
            "str" => Some("string"),
            "ip" => Some("ip"),
            _ => {
                self.at = start + 1;
                return Err(self.unexpected());
            }
        };
        self.symbol("(")?;
        let field = self.name()?;
        self.symbol(")")?;
        let expr = Expr::Field(field.clone());
        Ok(match kind {
            None => (field, expr),
            Some(kind) => (field, Expr::Cast(Box::new(expr), kind.to_owned())),
        })
    }

    /// A name with a `*` for any part of it.
    pub(super) fn pattern(&mut self) -> Result<String, SqlError> {
        let mut pattern = String::new();
        let mut end = None;
        while let Some((token, start)) = self.tokens.get(self.at) {
            if end.is_some_and(|end| end != *start) {
                break;
            }
            let part = match token {
                Token::Name(part) => part.as_str(),
                Token::Quoted(name) if pattern.is_empty() => {
                    pattern.clone_from(name);
                    self.at += 1;
                    return Ok(pattern);
                }
                Token::Symbol("*") => "*",
                _ => break,
            };
            pattern.push_str(part);
            end = Some(start + part.chars().count());
            self.at += 1;
        }
        if pattern.is_empty() {
            return Err(self.unexpected());
        }
        Ok(pattern)
    }

    /// Items after commas or spaces, up to the end of the command.
    pub(super) fn spaced<T>(
        &mut self,
        item: fn(&mut Self) -> Result<T, SqlError>,
    ) -> Result<Vec<T>, SqlError> {
        let mut items = vec![item(self)?];
        while self.take_symbol(",") || !self.is_done() {
            items.push(item(self)?);
        }
        Ok(items)
    }

    /// Whether the command ends here.
    pub(super) fn is_done(&self) -> bool {
        self.at >= self.tokens.len() || self.peek_symbol("|") || self.peek_symbol("]")
    }
}

#[cfg(test)]
mod tests;
