//! The commands that make other values of those of the rows (ADR 0416): `convert`, `fieldformat`, `spath` and `xyseries`.

use super::{Command, Parser, invalid};
use crate::{
    ppl::command::{Conversion, Convert, Series, To},
    sql::{SqlError, expression::Expr, lexer::Token},
};

impl Parser {
    /// The command `word`, whose name was read; `None` for one that is not here.
    pub(super) fn on_values(&mut self, word: &str) -> Option<Result<Command, SqlError>> {
        Some(match word {
            "convert" => self.convert(),
            "fieldformat" => self.fieldformat(),
            "spath" => self.spath(),
            "xyseries" => self.xyseries(),
            "foreach" => self.foreach(),
            "patterns" => self.patterns(),
            _ => return None,
        })
    }

    /// `[timeformat="%Y"] num(a) [as b][,] ctime(c)`.
    fn convert(&mut self) -> Result<Command, SqlError> {
        let format = if self.option("timeformat")? {
            Some(self.text()?)
        } else {
            None
        };
        let each = self.spaced(|parser| {
            let name = parser.name()?;
            parser.symbol("(")?;
            let field = parser.name()?;
            parser.symbol(")")?;
            let found = To::ALL
                .into_iter()
                .find(|to| to.name().eq_ignore_ascii_case(&name));
            let to = found.ok_or_else(|| {
                invalid(format!(
                    "Unsupported conversion function '{name}'. Supported functions are: [{}]",
                    To::ALL.map(To::name).join(", ")
                ))
            })?;
            let name = if parser.take_keyword("as") {
                Some(parser.name()?)
            } else {
                None
            };
            Ok(Conversion { to, field, name })
        })?;
        Ok(Command::Convert(Convert { format, each }))
    }

    /// `a = ["text".]b[." text"]`: an `eval` whose value may have a text before or after it.
    fn fieldformat(&mut self) -> Result<Command, SqlError> {
        self.list(|parser| {
            let name = parser.name()?;
            parser.symbol("=")?;
            let mut parts = Vec::new();
            if let Some((Token::Text(text), _)) = parser.tokens.get(parser.at)
                && let Some((Token::Name(next), start)) = parser.tokens.get(parser.at + 1)
                && let Some(rest) = next.strip_prefix('.')
            {
                parts.push(Expr::Literal(text.clone().into()));
                let next = (Token::Name(rest.to_owned()), *start);
                parser.at += 1;
                if rest.is_empty() {
                    parser.at += 1;
                } else {
                    let at = parser.at;
                    parser.tokens[at] = next;
                }
            }
            parser.split_dot();
            parts.push(parser.expression()?);
            if let Some((Token::Name(dot), _)) = parser.tokens.get(parser.at)
                && dot == "."
            {
                parser.at += 1;
                parts.push(Expr::Literal(parser.text()?.into()));
            }
            let value = match parts.len() {
                1 => parts.remove(0),
                _ => Expr::Call("concat".to_owned(), parts),
            };
            Ok((name, value))
        })
        .map(Command::Eval)
    }

    /// Splits `b.` before a text into the name and the dot.
    fn split_dot(&mut self) {
        if let Some([(Token::Name(name), start), (Token::Text(_), _)]) =
            self.tokens.get(self.at..self.at + 2)
            && let Some(name) = name.strip_suffix('.').filter(|name| !name.is_empty())
        {
            let (name, start) = (Token::Name(name.to_owned()), *start);
            self.tokens[self.at] = (Token::Name(".".to_owned()), start);
            self.tokens.insert(self.at, (name, start));
        }
    }

    /// `input=j [output=o] [path=a.b | a.b]`, in any order: the value at a path, or every value by its path.
    fn spath(&mut self) -> Result<Command, SqlError> {
        let (mut input, mut output, mut path) = (None, None, None);
        while !self.is_done() {
            if self.option("input")? {
                input = Some(self.name()?);
            } else if self.option("output")? {
                output = Some(self.name()?);
            } else {
                self.option("path")?;
                path = Some(match self.text() {
                    Ok(text) => text,
                    Err(_) => self.name()?,
                });
            }
        }
        let input = input.ok_or_else(|| invalid("`input` parameter is required for `spath`"))?;
        Ok(match path {
            Some(path) => {
                let args = vec![Expr::Field(input), Expr::Literal(path.clone().into())];
                let value = Expr::Call("json_extract".to_owned(), args);
                Command::Eval(vec![(output.unwrap_or(path), value)])
            }
            None => Command::Spath {
                output: output.unwrap_or_else(|| input.clone()),
                input,
            },
        })
    }

    /// `[sep=": "] [format="$AGG$: $VAL$"] a b in ("x", "y") c[,] d`.
    fn xyseries(&mut self) -> Result<Command, SqlError> {
        let mut between = ": ".to_owned();
        let mut format = None;
        loop {
            if self.option("sep")? {
                between = self.text()?;
            } else if self.option("format")? {
                format = Some(self.text()?);
            } else {
                break;
            }
        }
        let row = self.name()?;
        let column = self.name()?;
        self.keyword("in")?;
        self.symbol("(")?;
        let shown = self.list(Self::text)?;
        self.symbol(")")?;
        let values = self.spaced(Self::name)?;
        let format = format.unwrap_or_else(|| match values.len() {
            1 => "$VAL$".to_owned(),
            _ => format!("$AGG${between}$VAL$"),
        });
        Ok(Command::Series(Series {
            row,
            column,
            shown,
            values,
            format,
        }))
    }
}

#[cfg(test)]
mod tests;
