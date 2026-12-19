//! A `SELECT` statement of OpenSearch's SQL (ADR 0046): fields or `*` from one index expression, a `WHERE`
//! condition, `ORDER BY`, `LIMIT` and `OFFSET`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/basic/>

use serde_json::{Number, Value};

use super::{
    SqlError,
    lexer::{Token, tokens},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    pub columns: Columns,
    pub index: String,
    pub filter: Option<Condition>,
    pub order: Vec<Order>,
    pub limit: Option<u64>,
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Columns {
    /// `*`: every top-level field.
    All,
    Named(Vec<Column>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub field: String,
    pub alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub field: String,
    pub ascending: bool,
    /// Whether rows without the field come first: by default first ascending and last descending.
    pub nulls_first: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    And(Box<Condition>, Box<Condition>),
    Or(Box<Condition>, Box<Condition>),
    Not(Box<Condition>),
    Compare {
        field: String,
        op: Op,
        value: Value,
    },
    In {
        field: String,
        values: Vec<Value>,
        negated: bool,
    },
    Between {
        field: String,
        low: Value,
        high: Value,
        negated: bool,
    },
    Like {
        field: String,
        pattern: String,
        negated: bool,
    },
    Null {
        field: String,
        negated: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Parses one `SELECT` statement.
///
/// # Errors
///
/// OpenSearch's errors: a statement that is no query, a token out of place, or an early end.
pub fn parse(sql: &str) -> Result<Select, SqlError> {
    let read = tokens(sql).map_err(|at| {
        SqlError::parser(&sql.chars().skip(at).take(1).collect::<String>(), at + 1)
    })?;
    let mut parser = Parser {
        tokens: read,
        at: 0,
    };
    if !parser.is_keyword("SELECT") {
        return Err(SqlError::not_a_query(sql));
    }
    parser.at += 1;
    let select = parser.select()?;
    if parser.peek_symbol(";") {
        parser.at += 1;
    }
    match parser.tokens.get(parser.at) {
        None => Ok(select),
        Some(_) => Err(parser.unexpected()),
    }
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    at: usize,
}

impl Parser {
    fn select(&mut self) -> Result<Select, SqlError> {
        let columns = self.columns()?;
        self.keyword("FROM")?;
        let index = self.name()?;
        let filter = if self.take_keyword("WHERE") {
            Some(self.or()?)
        } else {
            None
        };
        let mut order = Vec::new();
        if self.take_keyword("ORDER") {
            self.keyword("BY")?;
            loop {
                order.push(self.order()?);
                if !self.take_symbol(",") {
                    break;
                }
            }
        }
        let mut limit = None;
        let mut offset = 0;
        if self.take_keyword("LIMIT") {
            let first = self.count()?;
            if self.take_symbol(",") {
                // MySQL's `LIMIT offset, count`.
                offset = first;
                limit = Some(self.count()?);
            } else {
                limit = Some(first);
            }
        }
        if self.take_keyword("OFFSET") {
            offset = self.count()?;
        }
        Ok(Select {
            columns,
            index,
            filter,
            order,
            limit,
            offset,
        })
    }

    fn columns(&mut self) -> Result<Columns, SqlError> {
        if self.take_symbol("*") {
            return Ok(Columns::All);
        }
        let mut columns = Vec::new();
        loop {
            let field = self.name()?;
            // `AS` is optional before an alias.
            let named = self.take_keyword("AS")
                || matches!(self.tokens.get(self.at), Some((Token::Name(word), _)) if !is_reserved(word))
                || matches!(self.tokens.get(self.at), Some((Token::Quoted(_), _)));
            let alias = if named { Some(self.name()?) } else { None };
            columns.push(Column { field, alias });
            if !self.take_symbol(",") {
                return Ok(Columns::Named(columns));
            }
        }
    }

    fn order(&mut self) -> Result<Order, SqlError> {
        let field = self.name()?;
        let ascending = if self.take_keyword("DESC") {
            false
        } else {
            self.take_keyword("ASC");
            true
        };
        let mut nulls_first = ascending;
        if self.take_keyword("NULLS") {
            nulls_first = if self.take_keyword("FIRST") {
                true
            } else {
                self.keyword("LAST")?;
                false
            };
        }
        Ok(Order {
            field,
            ascending,
            nulls_first,
        })
    }

    fn or(&mut self) -> Result<Condition, SqlError> {
        let mut left = self.and()?;
        while self.take_keyword("OR") {
            left = Condition::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Condition, SqlError> {
        let mut left = self.not()?;
        while self.take_keyword("AND") {
            left = Condition::And(Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Condition, SqlError> {
        if self.take_keyword("NOT") {
            return Ok(Condition::Not(Box::new(self.not()?)));
        }
        if self.take_symbol("(") {
            let inner = self.or()?;
            self.symbol(")")?;
            return Ok(inner);
        }
        self.predicate()
    }

    fn predicate(&mut self) -> Result<Condition, SqlError> {
        let field = self.name()?;
        if self.take_keyword("IS") {
            let negated = self.take_keyword("NOT");
            self.keyword("NULL")?;
            return Ok(Condition::Null { field, negated });
        }
        let negated = self.take_keyword("NOT");
        if self.take_keyword("IN") {
            self.symbol("(")?;
            let mut values = vec![self.literal()?];
            while self.take_symbol(",") {
                values.push(self.literal()?);
            }
            self.symbol(")")?;
            return Ok(Condition::In {
                field,
                values,
                negated,
            });
        }
        if self.take_keyword("BETWEEN") {
            let low = self.literal()?;
            self.keyword("AND")?;
            let high = self.literal()?;
            return Ok(Condition::Between {
                field,
                low,
                high,
                negated,
            });
        }
        if self.take_keyword("LIKE") {
            let Value::String(pattern) = self.literal()? else {
                return Err(self.unexpected_before());
            };
            return Ok(Condition::Like {
                field,
                pattern,
                negated,
            });
        }
        if negated {
            return Err(self.unexpected());
        }
        let op = match self.tokens.get(self.at) {
            Some((Token::Symbol("="), _)) => Op::Eq,
            Some((Token::Symbol("!=" | "<>"), _)) => Op::Ne,
            Some((Token::Symbol("<"), _)) => Op::Lt,
            Some((Token::Symbol("<="), _)) => Op::Le,
            Some((Token::Symbol(">"), _)) => Op::Gt,
            Some((Token::Symbol(">="), _)) => Op::Ge,
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        let value = self.literal()?;
        Ok(Condition::Compare { field, op, value })
    }

    fn literal(&mut self) -> Result<Value, SqlError> {
        let value = match self.tokens.get(self.at) {
            Some((Token::Text(text), _)) => Value::String(text.clone()),
            Some((Token::Number(text), _)) => number(text).ok_or_else(|| self.unexpected())?,
            Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("TRUE") => Value::Bool(true),
            Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("FALSE") => {
                Value::Bool(false)
            }
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        Ok(value)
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
            Some((Token::Name(word), _)) if !is_reserved(word) => {
                let word = word.clone();
                self.at += 1;
                Ok(word)
            }
            Some((Token::Quoted(word), _)) => {
                let word = word.clone();
                self.at += 1;
                Ok(word)
            }
            _ => Err(self.unexpected()),
        }
    }

    fn is_keyword(&self, keyword: &str) -> bool {
        matches!(self.tokens.get(self.at), Some((Token::Name(word), _)) if word.eq_ignore_ascii_case(keyword))
    }

    fn take_keyword(&mut self, keyword: &str) -> bool {
        let found = self.is_keyword(keyword);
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

    /// The error for the token at the current place, or for the end of the statement: OpenSearch names the token
    /// and the position just after it.
    fn unexpected(&self) -> SqlError {
        self.unexpected_at(self.at)
    }

    /// The error for the token just read.
    fn unexpected_before(&self) -> SqlError {
        self.unexpected_at(self.at.saturating_sub(1))
    }

    fn unexpected_at(&self, at: usize) -> SqlError {
        match self.tokens.get(at) {
            Some((token, start)) => {
                let text = shown(token);
                SqlError::parser(&text, start + text.chars().count())
            }
            None => SqlError::eof(),
        }
    }
}

/// A token as the error shows it.
fn shown(token: &Token) -> String {
    match token {
        Token::Name(text) | Token::Number(text) => text.clone(),
        Token::Quoted(text) => format!("`{text}`"),
        Token::Text(text) => format!("'{text}'"),
        Token::Symbol(symbol) => (*symbol).to_owned(),
    }
}

/// Words that end a column list or a condition, and so are no names there.
fn is_reserved(word: &str) -> bool {
    const RESERVED: &[&str] = &[
        "SELECT", "FROM", "WHERE", "ORDER", "BY", "LIMIT", "OFFSET", "AND", "OR", "NOT", "AS",
        "ASC", "DESC", "IN", "BETWEEN", "LIKE", "IS", "NULL", "NULLS", "GROUP", "HAVING",
    ];
    RESERVED
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(word))
}

fn number(text: &str) -> Option<Value> {
    if let Ok(whole) = text.parse::<i64>() {
        return Some(Value::Number(whole.into()));
    }
    text.parse::<f64>()
        .ok()
        .and_then(Number::from_f64)
        .map(Value::Number)
}

#[cfg(test)]
mod tests;
