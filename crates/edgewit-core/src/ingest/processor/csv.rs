//! `csv`: reads one line of CSV from a string field into `target_fields`, with OpenSearch's `CsvParser` rules:
//! quoted fields with doubled quotes, `trim` for spaces and tabs around unquoted fields, and `empty_value` for
//! empty ones. Fields are set as they are read, so a line that fails half-way leaves the first ones set.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/csv/>

use serde_json::Value;

use super::{Env, Flow, Step, case::not_a_string};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document},
};

#[derive(Debug)]
struct Csv {
    field: String,
    headers: Vec<String>,
    separator: char,
    quote: char,
    trim: bool,
    empty_value: Option<Value>,
    ignore_missing: bool,
}

/// Parses `csv`: `field`, `target_fields`, `separator`, `quote`, `trim`, `empty_value`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options, an empty `target_fields`, or a separator or quote that is not
/// one character.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let headers = config.list("target_fields")?;
    if headers.is_empty() {
        return Err(config.error(
            Some("target_fields"),
            "[target_fields] target fields list can't be empty",
        ));
    }
    let single = |config: &mut Config, name: &str, default: char, example: &str| {
        let text = config
            .opt_string(name)?
            .unwrap_or_else(|| default.to_string());
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => Ok(ch),
            _ => Err(config.error(
                Some(name),
                format!("[{name}] {name} has to be single character like {example}"),
            )),
        }
    };
    let separator = single(config, "separator", ',', ", or ;")?;
    let quote = single(config, "quote", '"', "\" or '")?;
    Ok(Box::new(Csv {
        field,
        headers,
        separator,
        quote,
        trim: config.boolean("trim", false)?,
        empty_value: config.take("empty_value"),
        ignore_missing: config.boolean("ignore_missing", false)?,
    }))
}

impl Step for Csv {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some(value) = doc.get_present(&self.field, self.ignore_missing)? else {
            return Ok(Flow::Continue);
        };
        let Value::String(line) = value else {
            return Err(not_a_string(&self.field, value));
        };
        let line: Vec<char> = line.chars().collect();
        Parser {
            csv: self,
            doc,
            line: &line,
            state: State::Start,
            builder: String::new(),
            header: 0,
            start: 0,
            at: 0,
        }
        .process()?;
        Ok(Flow::Continue)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Start,
    Unquoted,
    Quoted,
    QuotedEnd,
}

/// OpenSearch's `CsvParser` over one line.
struct Parser<'a> {
    csv: &'a Csv,
    doc: &'a mut Document,
    line: &'a [char],
    state: State,
    builder: String,
    header: usize,
    start: usize,
    at: usize,
}

fn is_whitespace(ch: char) -> bool {
    ch == ' ' || ch == '\t'
}

impl Parser<'_> {
    fn process(mut self) -> Result<(), IndexError> {
        let length = self.line.len();
        while self.at < length {
            let done = match self.state {
                State::Start => self.start_state()?,
                State::Unquoted => self.unquoted()?,
                State::Quoted => {
                    self.quoted();
                    false
                }
                State::QuotedEnd => self.quoted_end()?,
            };
            if done {
                return Ok(());
            }
            self.at += 1;
        }
        match self.state {
            State::Unquoted => {
                self.set_field(length)?;
            }
            State::QuotedEnd => {
                self.set_field(length - 1)?;
            }
            State::Quoted => return Err(IndexError::illegal_argument("Unmatched quote")),
            State::Start => {}
        }
        Ok(())
    }

    fn start_state(&mut self) -> Result<bool, IndexError> {
        while self.at < self.line.len() {
            let ch = self.line[self.at];
            if ch == self.csv.quote {
                self.state = State::Quoted;
                self.builder.clear();
                self.start = self.at + 1;
                return Ok(false);
            } else if ch == self.csv.separator {
                self.start += 1;
                self.builder.clear();
                if self.set_field(self.start)? {
                    return Ok(true);
                }
            } else if is_whitespace(ch) {
                if self.csv.trim {
                    self.start += 1;
                }
            } else {
                self.state = State::Unquoted;
                self.builder.clear();
                return Ok(false);
            }
            self.at += 1;
        }
        Ok(true)
    }

    fn unquoted(&mut self) -> Result<bool, IndexError> {
        let mut spaces = 0;
        while self.at < self.line.len() {
            let ch = self.line[self.at];
            if ch == '\n' || ch == '\r' || ch == self.csv.quote {
                return Err(IndexError::illegal_argument(format!(
                    "Illegal character inside unquoted field at {}",
                    self.at
                )));
            } else if self.csv.trim && is_whitespace(ch) {
                spaces += 1;
            } else if ch == self.csv.separator {
                self.state = State::Start;
                if self.set_field(self.at - spaces)? {
                    return Ok(true);
                }
                self.start = self.at + 1;
                return Ok(false);
            } else {
                spaces = 0;
            }
            self.at += 1;
        }
        Ok(false)
    }

    fn quoted(&mut self) {
        while self.at < self.line.len() {
            if self.line[self.at] == self.csv.quote {
                self.state = State::QuotedEnd;
                break;
            }
            self.at += 1;
        }
    }

    fn quoted_end(&mut self) -> Result<bool, IndexError> {
        if self.line[self.at] == self.csv.quote {
            self.builder.extend(&self.line[self.start..self.at - 1]);
            self.builder.push(self.csv.quote);
            self.start = self.at + 1;
            self.state = State::Quoted;
            return Ok(false);
        }
        let mut should_set = true;
        while self.at < self.line.len() {
            let ch = self.line[self.at];
            if is_whitespace(ch) {
                if should_set {
                    if self.set_field(self.at - 1)? {
                        return Ok(true);
                    }
                    should_set = false;
                }
            } else if ch == self.csv.separator {
                if should_set && self.set_field(self.at - 1)? {
                    return Ok(true);
                }
                self.start = self.at + 1;
                self.state = State::Start;
                return Ok(false);
            } else {
                return Err(IndexError::illegal_argument(format!(
                    "character '{ch}' after quoted field at {}",
                    self.at
                )));
            }
            self.at += 1;
        }
        Ok(true)
    }

    /// Sets the next header to the text from the field's start to `end`; whether every header is set.
    fn set_field(&mut self, end: usize) -> Result<bool, IndexError> {
        let part: String = self.line[self.start.min(end)..end].iter().collect();
        let value = if self.builder.is_empty() {
            part
        } else {
            self.builder.push_str(&part);
            self.builder.clone()
        };
        let header = &self.csv.headers[self.header];
        if !value.is_empty() {
            self.doc.set(header, Value::String(value))?;
        } else if let Some(empty) = &self.csv.empty_value {
            self.doc.set(header, empty.clone())?;
        }
        self.header += 1;
        Ok(self.header == self.csv.headers.len())
    }
}

#[cfg(test)]
mod tests;
