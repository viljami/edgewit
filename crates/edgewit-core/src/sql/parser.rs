//! The statements of OpenSearch's SQL (ADR 0046, ADR 0047): `SELECT` of fields, expressions or `*` from an
//! index expression, a `SELECT` or several of them joined (ADR 0331), with `WHERE`, `GROUP BY`, `HAVING`, `ORDER BY`, `LIMIT` and `OFFSET`; `SHOW TABLES LIKE` and
//! `DESCRIBE TABLES LIKE ... [COLUMNS LIKE ...]`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/basic/>

use serde_json::{Number, Value};

use super::{
    SqlError,
    lexer::{Token, tokens},
};

mod catalog;
mod column;
mod condition;
mod fold;
mod names;
mod nested;
mod statement;
mod table;
mod windows;

pub use statement::{Column, Columns, Expression, Item, Op, Order, Select, Statement};
pub use table::{How, Source, Table};

/// Parses one statement.
///
/// # Errors
///
/// OpenSearch's errors: a statement that is no query, a token out of place, or an early end.
pub fn parse(sql: &str) -> Result<Statement, SqlError> {
    let read = tokens(sql).map_err(|at| {
        SqlError::parser(&sql.chars().skip(at).take(1).collect::<String>(), at + 1)
    })?;
    if super::lexer::too_deep(&read) {
        return Err(SqlError::illegal_argument(super::lexer::TOO_DEEP));
    }
    let mut parser = Parser {
        text: sql,
        end: sql.chars().count(),
        tokens: nested::nested(sql, &read, 0)?,
        at: 0,
    };
    let statement = if parser.take_keyword("SELECT") {
        Statement::Select(Box::new(parser.select()?))
    } else if parser.take_keyword("SHOW") {
        return parser.catalog(false).map_err(|_| {
            SqlError::illegal_argument(
                "Expected syntax example: 'SHOW TABLES LIKE <table pattern>'",
            )
        });
    } else if parser.take_keyword("DESCRIBE") {
        return parser.catalog(true).map_err(|_| {
            SqlError::illegal_argument(
                "Expected syntax example: 'DESCRIBE TABLES LIKE <table pattern> [COLUMNS LIKE <column pattern>]'",
            )
        });
    } else {
        return Err(SqlError::not_a_query(sql));
    };
    parser.end(statement)
}

struct Parser<'a> {
    text: &'a str,
    /// Where the statement ends in `text`: at its end, or at the `)` after it.
    end: usize,
    tokens: Vec<(Token, usize)>,
    at: usize,
}

impl Parser<'_> {
    /// `statement`, when only a `;` follows it.
    fn end(&mut self, statement: Statement) -> Result<Statement, SqlError> {
        if self.peek_symbol(";") {
            self.at += 1;
        }
        match self.tokens.get(self.at) {
            None => Ok(statement),
            Some(_) => Err(self.unexpected()),
        }
    }

    fn select(&mut self) -> Result<Select, SqlError> {
        let start = self.at;
        let mut read = None;
        // What it reads comes first: it says what the names before it stand for.
        if let Some(from) = self.from() {
            self.at = from + 1;
            if let Ok(tables) = self.tables() {
                names::unqualify(&mut self.tokens, from, &Self::prefixes(&tables));
                read = Some((tables, self.at));
            }
            self.at = start;
        }
        let distinct = self.is_distinct();
        let columns = self.columns()?;
        if columns.are_values() && (self.at == self.tokens.len() || self.peek_symbol(";")) {
            return Select::of_values(columns).windowed();
        }
        self.keyword("FROM")?;
        let (tables, after) = match read {
            Some(read) => read,
            None => (self.tables()?, self.at),
        };
        self.at = after;
        let filter = if self.take_keyword("WHERE") {
            Some(self.condition()?)
        } else {
            None
        };
        let mut group = Vec::new();
        if self.take_keyword("GROUP") {
            self.keyword("BY")?;
            group = self.list(|parser| parser.group(&columns))?;
        }
        let having = if self.take_keyword("HAVING") {
            Some(names::unaliased(&self.condition()?, &columns))
        } else {
            None
        };
        let order = if self.take_keyword("ORDER") {
            self.keyword("BY")?;
            self.list(|parser| Ok(parser.order()?.on(&columns)))?
        } else {
            Vec::new()
        };
        let (limit, offset) = self.limits()?;
        let select = Select {
            distinct,
            columns,
            index: String::new(),
            tables,
            filter,
            group,
            having,
            order,
            limit,
            offset,
        };
        select.filtered().read()?.windowed()
    }

    /// `LIMIT count`, `LIMIT offset, count` (the `MySQL` form) and `OFFSET offset`.
    fn limits(&mut self) -> Result<(Option<u64>, u64), SqlError> {
        let mut limit = None;
        let mut offset = 0;
        if self.take_keyword("LIMIT") {
            let first = self.count()?;
            if self.take_symbol(",") {
                offset = first;
                limit = Some(self.count()?);
            } else {
                limit = Some(first);
            }
        }
        if self.take_keyword("OFFSET") {
            offset = self.count()?;
        }
        Ok((limit, offset))
    }

    /// One or more of what `item` reads, separated by commas.
    fn list<T>(
        &mut self,
        item: impl Fn(&mut Self) -> Result<T, SqlError>,
    ) -> Result<Vec<T>, SqlError> {
        let mut items = vec![item(self)?];
        while self.take_symbol(",") {
            items.push(item(self)?);
        }
        Ok(items)
    }

    fn columns(&mut self) -> Result<Columns, SqlError> {
        if !self.take_symbol("*") {
            return self.list(Self::column).map(Columns::Named);
        }
        if !self.take_symbol(",") {
            return Ok(Columns::All);
        }
        let mut columns = vec![Column::every()];
        columns.extend(self.list(Self::column)?);
        Ok(Columns::Named(columns))
    }

    fn order(&mut self) -> Result<Order, SqlError> {
        let item = self.item()?;
        let (field, expr) = (item.name().to_owned(), item.expr());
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
            expr,
            ascending,
            nulls_first,
        })
    }

    /// A `SHOW` or `DESCRIBE` pattern: a name with `%` and `_`, or a string.
    fn pattern(&mut self) -> Result<String, SqlError> {
        if let Some((Token::Text(text), _)) = self.tokens.get(self.at) {
            let text = text.clone();
            self.at += 1;
            return Ok(text);
        }
        self.name()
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

    /// The error for the token at the current place, or for the end of the statement: OpenSearch names the token
    /// and the position just after it.
    fn unexpected(&self) -> SqlError {
        self.unexpected_at(self.at)
    }

    /// The error for the token just read.
    fn unexpected_before(&self) -> SqlError {
        self.unexpected_at(self.at.saturating_sub(1))
    }

    pub(super) fn unexpected_at(&self, at: usize) -> SqlError {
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
        Token::Select(_) => "SELECT".to_owned(),
        // SQL reads no searches.
        Token::Search(_) => "[".to_owned(),
    }
}

/// Words that end a column list or a condition, and so are no names there.
pub(crate) fn is_reserved(word: &str) -> bool {
    const RESERVED: &[&str] = &[
        "SELECT", "FROM", "WHERE", "ORDER", "BY", "LIMIT", "OFFSET", "AND", "OR", "NOT", "AS",
        "ASC", "DESC", "IN", "BETWEEN", "LIKE", "IS", "NULL", "NULLS", "GROUP", "HAVING",
    ];
    RESERVED
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(word))
}

pub(crate) fn number(text: &str) -> Option<Value> {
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

/// The `SELECT` `sql` is, for tests.
#[cfg(test)]
pub(crate) fn select_of(sql: &str) -> Select {
    match parse(sql) {
        Ok(Statement::Select(select)) => *select,
        other => panic!("not a SELECT: {other:?}"),
    }
}

/// The field `name` compared with `value`, for tests.
#[cfg(test)]
pub(crate) fn compared(name: &str, op: Op, value: Value) -> super::expression::Expr {
    use super::expression::Expr;

    Expr::Compare(
        op,
        Box::new(Expr::Field(name.to_owned())),
        Box::new(Expr::Literal(value)),
    )
}
