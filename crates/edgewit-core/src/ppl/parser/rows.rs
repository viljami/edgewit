//! The commands that change the rows one by one or beside their neighbours (ADR 0408): `regex`, `parse`, `grok`, `rex`,
//! `replace`, `fillnull`, `trendline`, `addtotals`, `addcoltotals`, `flatten` and `transpose`.

use super::{Command, Parser};
use crate::{
    ppl::command::{Fill, Rex, Totals, Trend},
    sql::{SqlError, lexer::Token},
};

/// The most matches of a `rex` that a group may list (`plugins.ppl.rex.max_match.limit`).
const MOST_MATCHES: usize = 10;

/// The most rows that a `transpose` may show.
const MOST_ROWS: u64 = 10_000;

/// A command that parses and is refused.
fn invalid(message: impl Into<String>) -> SqlError {
    SqlError {
        reason: "Invalid Query".to_owned(),
        ..crate::ppl::illegal(message)
    }
}

impl Parser {
    /// The command `word`, whose name was read; `None` for one that is not here.
    pub(super) fn on_rows(&mut self, word: &str) -> Option<Result<Command, SqlError>> {
        Some(match word {
            "regex" => self.regex(),
            "parse" => self.parse(false),
            "grok" => self.parse(true),
            "rex" => self.rex(),
            "replace" => self.replace(),
            "fillnull" => self.fillnull().map(Command::Fillnull),
            "trendline" => self.trendline(),
            "addtotals" => self.totals(true),
            "addcoltotals" => self.totals(false),
            "flatten" => self.flatten(),
            "transpose" => self.transpose(),
            _ => return None,
        })
    }

    fn regex(&mut self) -> Result<Command, SqlError> {
        let field = self.name()?;
        let is_kept = !self.take_symbol("!=");
        if is_kept {
            self.symbol("=")?;
        }
        Ok(Command::Regex {
            field,
            pattern: self.text()?,
            is_kept,
        })
    }

    fn parse(&mut self, is_grok: bool) -> Result<Command, SqlError> {
        Ok(Command::Parse {
            source: self.expression()?,
            pattern: self.text()?,
            is_grok,
        })
    }

    fn rex(&mut self) -> Result<Command, SqlError> {
        self.keyword("field")?;
        self.symbol("=")?;
        let field = self.name()?;
        let mut pattern = None;
        let mut rex = Rex {
            field,
            pattern: String::new(),
            is_sed: false,
            most: 1,
            offsets: None,
        };
        while !self.is_done() {
            if pattern.is_none() && matches!(self.tokens.get(self.at), Some((Token::Text(_), _))) {
                pattern = Some(self.text()?);
            } else if self.option("mode")? {
                rex.is_sed = self.take_keyword("sed");
                if !rex.is_sed {
                    self.keyword("extract")?;
                }
            } else if self.option("max_match")? {
                rex.most = matches_of(self.whole()?)?;
            } else if self.option("offset_field")? {
                rex.offsets = Some(self.name()?);
            } else {
                return Err(self.unexpected());
            }
        }
        rex.pattern = pattern.ok_or_else(|| self.unexpected())?;
        if rex.is_sed && rex.offsets.is_some() {
            return Err(invalid(
                "Rex command: offset_field cannot be used with mode=sed. The offset_field option is only supported in \
                 extract mode.",
            ));
        }
        Ok(Command::Rex(rex))
    }

    fn replace(&mut self) -> Result<Command, SqlError> {
        let pairs = self.list(|parser| {
            let from = parser.text()?;
            parser.keyword("with")?;
            Ok((from, parser.text()?))
        })?;
        self.keyword("in")?;
        let fields = self.list(Self::name)?;
        for (at, field) in fields.iter().enumerate() {
            if fields[..at].contains(field) {
                return Err(invalid(format!(
                    "Duplicate fields [{field}] in Replace command"
                )));
            }
        }
        Ok(Command::Replace { pairs, fields })
    }

    /// `with 0 [in a, b]`, `using a = 0, b = c`, or `value=0 [a b]`.
    fn fillnull(&mut self) -> Result<Fill, SqlError> {
        if self.take_keyword("using") {
            return Ok(Fill::Each(self.list(|parser| {
                let field = parser.name()?;
                parser.symbol("=")?;
                Ok((field, parser.expression()?))
            })?));
        }
        let (value, fields) = if self.option("value")? {
            let value = self.expression()?;
            let fields = if self.is_done() {
                Vec::new()
            } else {
                self.spaced(Self::name)?
            };
            (value, fields)
        } else {
            self.keyword("with")?;
            let value = self.expression()?;
            let fields = if self.take_keyword("in") {
                self.list(Self::name)?
            } else {
                Vec::new()
            };
            (value, fields)
        };
        if fields.is_empty() {
            return Ok(Fill::All(value));
        }
        let each = fields.into_iter().map(|field| (field, value.clone()));
        Ok(Fill::Each(each.collect()))
    }

    fn trendline(&mut self) -> Result<Command, SqlError> {
        let mut sort = None;
        if self.take_keyword("sort") {
            let (order, ..) = self.order()?;
            // Unlike those of `sort`, rows without a value come last ascending.
            sort = Some(crate::sql::parser::Order {
                nulls_first: !order.ascending,
                ..order
            });
        }
        let mut trends = Vec::new();
        while trends.is_empty() || !self.is_done() {
            trends.push(self.trend()?);
        }
        Ok(Command::Trendline { sort, trends })
    }

    fn trend(&mut self) -> Result<Trend, SqlError> {
        let is_weighted = self.take_keyword("wma");
        if !is_weighted {
            self.keyword("sma")?;
        }
        self.symbol("(")?;
        let points = self.whole()?;
        self.symbol(",")?;
        let field = self.name()?;
        self.symbol(")")?;
        let points = usize::try_from(points)
            .ok()
            .filter(|points| *points > 0)
            .ok_or_else(|| SqlError {
                kind: "SyntaxCheckException".to_owned(),
                ..invalid("Number of trendline data-points must be greater than or equal to 1")
            })?;
        let name = if self.take_keyword("as") {
            self.name()?
        } else {
            format!("{field}_trendline")
        };
        Ok(Trend {
            is_weighted,
            points,
            field,
            name,
        })
    }

    /// The options and fields of `addtotals`, or without `has_rows` of `addcoltotals`, in any order.
    fn totals(&mut self, has_rows: bool) -> Result<Command, SqlError> {
        let mut row = has_rows;
        let mut row_name = "Total".to_owned();
        let mut totals = Totals {
            row: None,
            column: !has_rows,
            label_field: None,
            label: "Total".to_owned(),
            fields: Vec::new(),
        };
        while !self.is_done() {
            if has_rows && self.option("row")? {
                row = self.flag()?;
            } else if has_rows && self.option("col")? {
                totals.column = self.flag()?;
            } else if has_rows && self.option("fieldname")? {
                row_name = self.text()?;
            } else if self.option("labelfield")? {
                totals.label_field = Some(self.text()?);
            } else if self.option("label")? {
                totals.label = self.text()?;
            } else {
                totals.fields.push(self.name()?);
                self.take_symbol(",");
            }
        }
        totals.row = row.then_some(row_name);
        Ok(Command::Totals(totals))
    }

    fn flatten(&mut self) -> Result<Command, SqlError> {
        let field = self.name()?;
        let aliases = if self.take_keyword("as") {
            let is_listed = self.take_symbol("(");
            let names = if is_listed {
                self.list(Self::name)?
            } else {
                vec![self.name()?]
            };
            if is_listed {
                self.symbol(")")?;
            }
            Some(names)
        } else {
            None
        };
        Ok(Command::Flatten { field, aliases })
    }

    fn transpose(&mut self) -> Result<Command, SqlError> {
        let mut rows = 5;
        let mut column = "column".to_owned();
        while !self.is_done() {
            if self.option("column_name")? {
                column = self.text()?;
            } else {
                rows = self.whole()?;
            }
        }
        let rows = u64::try_from(rows)
            .ok()
            .filter(|rows| *rows > 0)
            .ok_or_else(|| crate::ppl::illegal("maxRows must be positive"))?;
        if rows > MOST_ROWS {
            return Err(invalid(format!(
                "Maximum limit to transpose is {MOST_ROWS}"
            )));
        }
        Ok(Command::Transpose { rows, column })
    }

    /// Takes `name=`, where it stands here.
    pub(super) fn option(&mut self, name: &str) -> Result<bool, SqlError> {
        let follows = matches!(self.tokens.get(self.at + 1), Some((Token::Symbol("="), _)));
        if !follows || !self.take_keyword(name) {
            return Ok(false);
        }
        self.symbol("=")?;
        Ok(true)
    }

    pub(super) fn flag(&mut self) -> Result<bool, SqlError> {
        let is_on = self.take_keyword("true");
        if !is_on {
            self.keyword("false")?;
        }
        Ok(is_on)
    }

    fn text(&mut self) -> Result<String, SqlError> {
        let Some((Token::Text(text), _)) = self.tokens.get(self.at) else {
            return Err(self.unexpected());
        };
        let text = text.clone();
        self.at += 1;
        Ok(text)
    }

    /// A whole number, which may be negative.
    fn whole(&mut self) -> Result<i64, SqlError> {
        let Some((Token::Number(text), _)) = self.tokens.get(self.at) else {
            return Err(self.unexpected());
        };
        let whole = text.parse().map_err(|_| self.unexpected())?;
        self.at += 1;
        Ok(whole)
    }
}

/// How many matches `max_match` asks for: 0 is as many as there may be, and a negative one the first.
fn matches_of(asked: i64) -> Result<usize, SqlError> {
    match usize::try_from(asked) {
        Ok(0) => Ok(MOST_MATCHES),
        Ok(most) if most > MOST_MATCHES => Err(invalid(format!(
            "Rex command max_match value ({most}) exceeds the configured limit ({MOST_MATCHES}). Consider using a smaller \
             max_match value or adjust the plugins.ppl.rex.max_match.limit setting."
        ))),
        Ok(most) => Ok(most),
        Err(_) => Ok(1),
    }
}

#[cfg(test)]
mod tests;
