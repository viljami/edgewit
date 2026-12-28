//! The commands that put values into ranges, and that take lists apart and make them (ADR 0414): `bin`, `expand`,
//! `mvexpand`, `mvcombine` and `nomv`.

use super::{Command, Parser, invalid};
use crate::{
    java_number::parse_double,
    ppl::command::{Bin, Width},
    sql::{SqlError, expression::Step, lexer::Token},
};

/// How many ranges `bins` may ask for.
const BINS: std::ops::RangeInclusive<i64> = 2..=50_000;

/// The options of a `bin` as they are read.
#[derive(Debug, Default)]
struct Options {
    span: Option<String>,
    least: Option<f64>,
    count: Option<u32>,
    start: Option<f64>,
    end: Option<f64>,
    align: Option<String>,
}

/// Keeps the `value` of the option `name`, which stands once.
fn put<T>(option: &mut Option<T>, name: &str, value: T) -> Result<(), SqlError> {
    if option.is_some() {
        return Err(invalid(format!(
            "Duplicate {name} parameter in bin command"
        )));
    }
    *option = Some(value);
    Ok(())
}

impl Parser {
    /// The command `word`, whose name was read; `None` for one that is not here.
    pub(super) fn on_lists(&mut self, word: &str) -> Option<Result<Command, SqlError>> {
        Some(match word {
            "bin" => self.bin(),
            "expand" => self.expand(),
            "mvexpand" => self.mvexpand(),
            "mvcombine" => self.mvcombine(),
            "nomv" => self.name().map(Command::Lines),
            _ => return None,
        })
    }

    fn bin(&mut self) -> Result<Command, SqlError> {
        let field = self.name()?;
        let mut options = Options::default();
        while self.bin_option(&mut options)? {}
        let name = if self.take_keyword("as") {
            self.name()?
        } else {
            field.clone()
        };
        // Where several say how wide the ranges are, the first of these does.
        let width = match options {
            Options {
                span: Some(span), ..
            } => Width::Span(span),
            Options {
                least: Some(least), ..
            } => Width::Least(least),
            Options {
                count: Some(count), ..
            } => Width::Count(count),
            Options {
                start: None,
                end: None,
                ..
            } => Width::Default,
            Options { start, end, .. } => Width::Ends(start, end),
        };
        Ok(Command::Bin(Bin {
            field,
            name,
            width,
            align: options.align,
        }))
    }

    fn bin_option(&mut self, options: &mut Options) -> Result<bool, SqlError> {
        if self.option("span")? {
            put(&mut options.span, "span", self.width()?)?;
        } else if self.option("minspan")? {
            let start = self.at;
            let text = self.width()?;
            let digits = text.trim_end_matches(char::is_alphabetic);
            let Some(least) = parse_double(digits).filter(|_| !text.contains("log")) else {
                self.at = start;
                return Err(self.unexpected());
            };
            put(&mut options.least, "minspan", least)?;
        } else if self.option("bins")? {
            let count = self.whole()?;
            let known = Some(count).filter(|count| BINS.contains(count));
            let known = known.and_then(|count| u32::try_from(count).ok());
            let known = known.ok_or_else(|| {
                invalid(format!(
                    "The bins parameter must be between 2 and 50000, got: {count}"
                ))
            })?;
            put(&mut options.count, "bins", known)?;
        } else if self.option("start")? {
            put(&mut options.start, "start", self.real()?)?;
        } else if self.option("end")? {
            put(&mut options.end, "end", self.real()?)?;
        } else if self.option("aligntime")? {
            let align = match self.tokens.get(self.at) {
                Some((Token::Number(text) | Token::Text(text), _)) => text.clone(),
                Some((Token::Name(word), _))
                    if ["earliest", "latest"].contains(&word.to_ascii_lowercase().as_str()) =>
                {
                    word.to_ascii_lowercase()
                }
                _ => return Err(self.unexpected()),
            };
            self.at += 1;
            put(&mut options.align, "aligntime", align)?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// `10`, `1h`, `log10` or `2log10`, as written.
    fn width(&mut self) -> Result<String, SqlError> {
        let start = self.at;
        let is_log = |text: &str| {
            let text = text.to_ascii_lowercase();
            text.split_once("log").is_some_and(|(before, base)| {
                let is_number = |text: &str| text.is_empty() || parse_double(text).is_some();
                is_number(before) && (base == "e" || !base.is_empty() && is_number(base))
            }) || text == "ln"
        };
        if let Some((Token::Name(word), _)) = self.tokens.get(start)
            && is_log(word)
        {
            self.at += 1;
            return Ok(self.written(start));
        }
        let text = self.length()?;
        let number = text.trim_end_matches(char::is_alphabetic);
        let is_unit = Step::read(&format!("1{}", &text[number.len()..])).is_some();
        let is_unit = is_unit && !number.starts_with('-');
        if is_log(&text) || is_unit && number.len() == text.len() {
            return Ok(text);
        }
        if !is_unit {
            self.at = start;
            return Err(self.unexpected());
        }
        if number.contains('.') {
            return Err(invalid(format!(
                "Span length [{text}] is invalid: floating-point time intervals are not supported."
            )));
        }
        Ok(text)
    }

    fn real(&mut self) -> Result<f64, SqlError> {
        let Some((Token::Number(text), _)) = self.tokens.get(self.at) else {
            return Err(self.unexpected());
        };
        let real = parse_double(text).ok_or_else(|| self.unexpected())?;
        self.at += 1;
        Ok(real)
    }

    fn expand(&mut self) -> Result<Command, SqlError> {
        let field = self.name()?;
        let name = if self.take_keyword("as") {
            self.name()?
        } else {
            field.clone()
        };
        Ok(Command::Expand {
            field,
            name,
            most: None,
            is_lenient: false,
        })
    }

    fn mvexpand(&mut self) -> Result<Command, SqlError> {
        let field = self.name()?;
        let most = if self.option("limit")? {
            let most = self.count()?;
            if most == 0 {
                return Err(invalid("Limit must be a positive number, got: 0"));
            }
            Some(usize::try_from(most).unwrap_or(usize::MAX))
        } else {
            None
        };
        Ok(Command::Expand {
            name: field.clone(),
            field,
            most,
            is_lenient: true,
        })
    }

    /// `mvcombine <field> [delim='-']`. The list has no use for what would stand between the values, in OpenSearch too.
    fn mvcombine(&mut self) -> Result<Command, SqlError> {
        let field = self.name()?;
        if self.option("delim")? {
            self.text()?;
        }
        Ok(Command::Combine(field))
    }
}

#[cfg(test)]
mod tests;
