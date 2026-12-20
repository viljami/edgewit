//! PPL queries (ADR 0048, ADR 0050): `[search] source=<index>[, <index>] [<condition>]`, then commands after `|`:
//! `where`, `fields`, `sort`, `head`, `rename`, `stats`, `eval`, `dedup`, `top` and `rare`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/ppl/functions/>

use serde_json::Value;

use super::{syntax, unsupported};
use crate::sql::{
    SqlError,
    expression::Expr,
    lexer::{Token, tokens},
    parser::{Aggregate, Condition, Function, Order},
};

mod expression;
mod reduce;

/// A query: the index expression, the search's condition, and the commands after it.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub index: String,
    pub filter: Option<Condition>,
    pub commands: Vec<Command>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Where(Condition),
    /// `fields [+] a, b` keeps the fields, `fields - a, b` drops them.
    Fields {
        exclude: bool,
        names: Vec<String>,
    },
    Sort(Vec<Order>),
    Head {
        count: u64,
        from: u64,
    },
    /// `rename a as b, c as d`.
    Rename(Vec<(String, String)>),
    /// `stats count() as c, avg(n) by k`: each aggregate with its alias, and the fields to group by.
    Stats {
        aggregates: Vec<(Aggregate, Option<String>)>,
        by: Vec<String>,
    },
    /// `eval a = n + 1, b = upper(k)`: each field and its expression, in order.
    Eval(Vec<(String, Expr)>),
    /// `dedup [count] a, b [keepempty=true] [consecutive=true]`.
    Dedup {
        count: u64,
        fields: Vec<String>,
        keepempty: bool,
        consecutive: bool,
    },
    /// `top [count] a, b [by c]`, or `rare` with `rare` set: the most (or least) common values and their counts.
    Top {
        rare: bool,
        count: u64,
        fields: Vec<String>,
        by: Vec<String>,
    },
}

/// The commands PPL has that Edgewit does not run yet.
const LATER: &[&str] = &[
    "parse",
    "grok",
    "patterns",
    "trendline",
    "eventstats",
    "fillnull",
    "expand",
    "flatten",
    "join",
    "lookup",
    "append",
    "timechart",
    "chart",
    "bin",
    "reverse",
    "regex",
    "rex",
    "spath",
    "describe",
    "show",
    "explain",
    "ml",
    "kmeans",
    "ad",
];

/// Parses a query.
///
/// # Errors
///
/// `SyntaxCheckException` for a query that does not parse, and an unsupported command.
pub fn parse(query: &str) -> Result<Query, SqlError> {
    let read = tokens(query).map_err(|at| {
        let token: String = query.chars().skip(at).take(1).collect();
        syntax(&token, &query.chars().take(at + 1).collect::<String>())
    })?;
    if crate::sql::lexer::too_deep(&read) {
        return Err(SqlError {
            status: 400,
            kind: "IllegalArgumentException".to_owned(),
            reason: "Invalid Query".to_owned(),
            details: crate::sql::lexer::TOO_DEEP.to_owned(),
        });
    }
    let mut parser = Parser {
        text: query.to_owned(),
        tokens: read,
        at: 0,
    };
    parser.take_keyword("search");
    parser.keyword("source")?;
    parser.symbol("=")?;
    let mut indices = vec![parser.name()?];
    while parser.take_symbol(",") {
        indices.push(parser.name()?);
    }
    let filter = if parser.at < parser.tokens.len() && !parser.peek_symbol("|") {
        Some(parser.or()?)
    } else {
        None
    };
    let mut commands = Vec::new();
    while parser.take_symbol("|") {
        commands.push(parser.command()?);
    }
    if parser.at < parser.tokens.len() {
        return Err(parser.unexpected());
    }
    Ok(Query {
        index: indices.join(","),
        filter,
        commands,
    })
}

struct Parser {
    text: String,
    tokens: Vec<(Token, usize)>,
    at: usize,
}

impl Parser {
    fn command(&mut self) -> Result<Command, SqlError> {
        let Some((Token::Name(word), _)) = self.tokens.get(self.at) else {
            return Err(self.unexpected());
        };
        let word = word.to_ascii_lowercase();
        if LATER.contains(&word.as_str()) {
            return Err(unsupported(&format!("The [{word}] command")));
        }
        self.at += 1;
        match word.as_str() {
            "where" => Ok(Command::Where(self.or()?)),
            "fields" => {
                let exclude = self.take_symbol("-");
                if !exclude {
                    self.take_symbol("+");
                }
                Ok(Command::Fields {
                    exclude,
                    names: self.list(Self::name)?,
                })
            }
            "sort" => Ok(Command::Sort(self.list(Self::order)?)),
            "head" => {
                let count = self.optional_count(10)?;
                let from = if self.take_keyword("from") {
                    self.count()?
                } else {
                    0
                };
                Ok(Command::Head { count, from })
            }
            "rename" => Ok(Command::Rename(self.list(|parser| {
                let from = parser.name()?;
                parser.keyword("as")?;
                Ok((from, parser.name()?))
            })?)),
            "stats" => {
                let aggregates = self.list(|parser| {
                    let aggregate = parser.aggregate()?;
                    let alias = if parser.take_keyword("as") {
                        Some(parser.name()?)
                    } else {
                        None
                    };
                    Ok((aggregate, alias))
                })?;
                let by = if self.take_keyword("by") {
                    self.list(Self::name)?
                } else {
                    Vec::new()
                };
                Ok(Command::Stats { aggregates, by })
            }
            "eval" => self.eval(),
            "dedup" => self.dedup(),
            "top" | "rare" => self.top(word == "rare"),
            _ => {
                self.at -= 1;
                Err(self.unexpected())
            }
        }
    }

    /// `[+|-] field [asc|desc]`: rows without the field first ascending and last descending.
    fn order(&mut self) -> Result<Order, SqlError> {
        let mut ascending = !self.take_symbol("-");
        if ascending {
            self.take_symbol("+");
        }
        let field = self.name()?;
        if self.take_keyword("desc") {
            ascending = false;
        } else {
            self.take_keyword("asc");
        }
        Ok(Order {
            field,
            ascending,
            nulls_first: ascending,
        })
    }

    /// `count()`, `count(f)`, `sum(f)`, `avg(f)`, `min(f)`, `max(f)`, `dc(f)` or `distinct_count(f)`, named as
    /// written.
    fn aggregate(&mut self) -> Result<Aggregate, SqlError> {
        let Some((Token::Name(word), _)) = self.tokens.get(self.at) else {
            return Err(self.unexpected());
        };
        let written = word.clone();
        let (function, distinct) = match written.to_ascii_lowercase().as_str() {
            "count" => (Function::Count, false),
            "sum" => (Function::Sum, false),
            "avg" => (Function::Avg, false),
            "min" => (Function::Min, false),
            "max" => (Function::Max, false),
            "dc" | "distinct_count" => (Function::Count, true),
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        self.symbol("(")?;
        let field = if function == Function::Count && !distinct && self.peek_symbol(")") {
            None
        } else {
            Some(self.name()?)
        };
        self.symbol(")")?;
        Ok(Aggregate {
            function,
            name: format!("{written}({})", field.as_deref().unwrap_or_default()),
            field,
            distinct,
        })
    }

    fn list<T>(&mut self, item: fn(&mut Self) -> Result<T, SqlError>) -> Result<Vec<T>, SqlError> {
        let mut items = vec![item(self)?];
        while self.take_symbol(",") {
            items.push(item(self)?);
        }
        Ok(items)
    }

    fn count(&mut self) -> Result<u64, SqlError> {
        match self.tokens.get(self.at) {
            Some((Token::Number(text), _)) => {
                let count = text.parse().map_err(|_| self.unexpected())?;
                self.at += 1;
                Ok(count)
            }
            _ => Err(self.unexpected()),
        }
    }

    fn name(&mut self) -> Result<String, SqlError> {
        match self.tokens.get(self.at) {
            Some((Token::Name(word) | Token::Quoted(word), _)) => {
                let word = word.clone();
                self.at += 1;
                Ok(word)
            }
            _ => Err(self.unexpected()),
        }
    }

    fn literal(&mut self) -> Result<Value, SqlError> {
        let value = match self.tokens.get(self.at) {
            Some((Token::Text(text), _)) => Value::String(text.clone()),
            Some((Token::Number(text), _)) => {
                crate::sql::parser::number(text).ok_or_else(|| self.unexpected())?
            }
            Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("true") => Value::Bool(true),
            Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("false") => {
                Value::Bool(false)
            }
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        Ok(value)
    }

    fn take_keyword(&mut self, keyword: &str) -> bool {
        let found = matches!(self.tokens.get(self.at), Some((Token::Name(word), _)) if word.eq_ignore_ascii_case(keyword));
        if found {
            self.at += 1;
        }
        found
    }

    fn keyword(&mut self, keyword: &str) -> Result<(), SqlError> {
        if self.take_keyword(keyword) {
            Ok(())
        } else {
            Err(self.unexpected())
        }
    }

    fn peek_symbol(&self, symbol: &str) -> bool {
        matches!(self.tokens.get(self.at), Some((Token::Symbol(found), _)) if *found == symbol)
    }

    fn take_symbol(&mut self, symbol: &str) -> bool {
        let found = self.peek_symbol(symbol);
        if found {
            self.at += 1;
        }
        found
    }

    fn symbol(&mut self, symbol: &str) -> Result<(), SqlError> {
        if self.take_symbol(symbol) {
            Ok(())
        } else {
            Err(self.unexpected())
        }
    }

    /// The error at the current token: the query up to its end, or all of it at the end.
    fn unexpected(&self) -> SqlError {
        let Some((token, _)) = self.tokens.get(self.at) else {
            return syntax("<EOF>", &self.text);
        };
        let shown = match token {
            Token::Name(text) | Token::Number(text) => text.clone(),
            Token::Quoted(text) => format!("`{text}`"),
            Token::Text(text) => format!("'{text}'"),
            Token::Symbol(symbol) => (*symbol).to_owned(),
        };
        let end = self
            .tokens
            .get(self.at + 1)
            .map_or(self.text.chars().count(), |(_, next)| *next);
        let before: String = self
            .text
            .chars()
            .take(end)
            .collect::<String>()
            .trim_end()
            .to_owned();
        syntax(&shown, &before)
    }
}

#[cfg(test)]
mod tests;
