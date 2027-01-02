//! PPL queries (ADR 0048, ADR 0050, ADR 0408, ADR 0409, ADR 0414, ADR 0416, ADR 0485): `[search] [<terms>] source=<index>[, <index>] [<terms>]`, then commands after `|`,
//! each a [`Command`].
//! <https://docs.opensearch.org/3.10/search-plugins/sql/ppl/functions/>

use super::{command::Command, syntax, terms::Term};
use crate::sql::{
    SqlError,
    expression::Expr,
    lexer::{Token, tokens},
};

mod charts;
mod each;
mod graph;
mod learn;
mod lists;
mod made;
mod names;
mod outside;
mod patterns;
mod reduce;
mod rest;
mod rows;
mod searches;
mod stats;
mod subsearches;
mod terms;
mod values;
mod wrap;

/// A query: the index expression, what it searches for, and the commands after it.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    /// Empty where the first command brings the rows.
    pub index: String,
    /// What the index is called in names: `source=a as b`.
    pub alias: Option<String>,
    /// What is searched for beside the source, until the mappings are known and it is part of `filter`.
    pub terms: Vec<Term>,
    pub filter: Option<Expr>,
    pub commands: Vec<Command>,
}

/// The forms in which `explain` can show a query.
const MODES: &[&str] = &["simple", "standard", "cost", "extended"];

/// What `explain [mode] <query>` asks for: the mode, `standard` without one, and the query.
#[must_use]
pub fn explained(query: &str) -> Option<(String, &str)> {
    let (first, rest) = query.trim_start().split_once(char::is_whitespace)?;
    if !first.eq_ignore_ascii_case("explain") {
        return None;
    }
    let rest = rest.trim_start();
    let mode = rest
        .split_once(char::is_whitespace)
        .and_then(|(word, rest)| {
            let word = word.to_ascii_lowercase();
            MODES.contains(&word.as_str()).then_some((word, rest))
        });
    Some(mode.unwrap_or_else(|| ("standard".to_owned(), rest)))
}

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
        index: String::new(),
        depth: 0,
    };
    let query = parser.query()?;
    if parser.at < parser.tokens.len() {
        return Err(parser.unexpected());
    }
    Ok(query)
}

impl Query {
    /// Every row of `index`.
    #[must_use]
    pub fn of_index(index: String) -> Self {
        Self {
            index,
            alias: None,
            terms: Vec::new(),
            filter: None,
            commands: Vec::new(),
        }
    }

    /// Every index expression that the query reads.
    #[must_use]
    pub fn indices(&self) -> Vec<&str> {
        let own = Some(self.index.as_str()).filter(|index| !index.is_empty());
        let mut found: Vec<&str> = own.into_iter().collect();
        let mut commands: Vec<&Command> = self.commands.iter().collect();
        while let Some(command) = commands.pop() {
            if let Command::AppendPipe(inner) = command {
                commands.extend(inner);
            }
            let within = command
                .subsearches()
                .into_iter()
                .map(|search| &search.query);
            for search in command.searches().into_iter().chain(within) {
                found.extend(search.indices());
            }
        }
        found
    }

    /// The index whose fields a `describe` lists, which reads its mappings alone.
    #[must_use]
    pub fn described(&self) -> Option<&str> {
        match self.commands.first() {
            Some(Command::Describe(index)) => Some(index),
            _ => None,
        }
    }
}

/// A command that parses and is refused.
fn invalid(message: impl Into<String>) -> SqlError {
    SqlError {
        reason: "Invalid Query".to_owned(),
        ..super::illegal(message)
    }
}

struct Parser {
    text: String,
    tokens: Vec<(Token, usize)>,
    at: usize,
    /// The index of the query that is being read.
    index: String,
    /// How many brackets with a search are open.
    depth: usize,
}

impl Parser {
    /// A query, up to its end or to the bracket after it.
    fn query(&mut self) -> Result<Query, SqlError> {
        let is_whole = self.at == 0;
        let has_pipe = self.take_symbol("|");
        let made = if is_whole { self.made()? } else { None };
        if let Some(start) = made.map_or_else(|| self.start(), |made| Ok(Some(made)))? {
            self.index = String::new();
            return self.after(start);
        }
        if has_pipe {
            return Err(self.unexpected());
        }
        self.take_keyword("search");
        let mut terms = Vec::new();
        self.terms(&mut terms, false)?;
        if !self.is_at_source() {
            return Err(self.unexpected());
        }
        self.at += 1;
        self.symbol("=")?;
        if terms.is_empty()
            && let Some(outside) = self.outside()?
        {
            self.index = String::new();
            return self.after(outside);
        }
        self.index = self.list(Self::name)?.join(",");
        let index = self.index.clone();
        let alias = if self.take_keyword("as") {
            Some(self.name()?)
        } else {
            None
        };
        self.terms(&mut terms, true)?;
        let commands = if self.take_symbol("|") {
            self.pipeline()?
        } else {
            Vec::new()
        };
        Ok(Query {
            index,
            alias,
            terms,
            filter: None,
            commands,
        })
    }

    /// The query that starts with the rows of `start`.
    fn after(&mut self, start: Command) -> Result<Query, SqlError> {
        let mut commands = vec![start];
        if self.take_symbol("|") {
            commands.extend(self.pipeline()?);
        }
        Ok(Query {
            commands,
            ..Query::of_index(String::new())
        })
    }

    /// Commands with `|` between them.
    fn pipeline(&mut self) -> Result<Vec<Command>, SqlError> {
        let mut commands = Vec::new();
        loop {
            // `sort 3 n` keeps the first three rows.
            let kept = self.kept_by_sort();
            match self.charted() {
                Some(chart) => commands.extend(chart?),
                None if self.take_keyword("timewrap") => commands.push(self.timewrap(&commands)?),
                None => match self.command()? {
                    // A search in brackets may name a field that is made before it in the same `eval`.
                    eval @ Command::Eval(_) if eval.asks() => commands.extend(eval.each_apart()),
                    command => commands.push(command),
                },
            }
            commands.extend(kept.map(|count| Command::Head { count, from: 0 }));
            if !self.take_symbol("|") {
                return Ok(commands);
            }
        }
    }

    fn command(&mut self) -> Result<Command, SqlError> {
        let Some((Token::Name(word), _)) = self.tokens.get(self.at) else {
            return Err(self.unexpected());
        };
        let word = word.to_ascii_lowercase();
        self.at += 1;
        match word.as_str() {
            "where" => {
                self.searches_read()?;
                Ok(Command::Where(self.expression()?))
            }
            "fields" | "table" => self.fields(),
            "sort" => self.sort(),
            "head" => {
                let count = self.optional_count(10)?;
                let from = if self.take_keyword("from") {
                    self.count()?
                } else {
                    0
                };
                Ok(Command::Head { count, from })
            }
            "rename" => self.rename(),
            "reverse" => Ok(Command::Reverse),
            "stats" => {
                self.searches_read()?;
                self.stats()
            }
            "eval" => {
                self.searches_read()?;
                self.eval()
            }
            "dedup" => self.dedup(),
            "top" | "rare" => self.top(word == "rare"),
            "eventstats" => self.eventstats(),
            "streamstats" => self.streamstats(),
            _ => {
                if let Some(command) = self.on_rows(&word) {
                    return command;
                }
                if let Some(command) = self.on_lists(&word) {
                    return command;
                }
                if let Some(command) = self.on_values(&word) {
                    return command;
                }
                if let Some(command) = self.on_searches(&word) {
                    return command;
                }
                if let Some(command) = self.on_learning(&word) {
                    return command;
                }
                self.at -= 1;
                Err(self.unexpected())
            }
        }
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
            // PPL reads no `SELECT`.
            Token::Select(_) => "SELECT".to_owned(),
            Token::Search(_) => "[".to_owned(),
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
