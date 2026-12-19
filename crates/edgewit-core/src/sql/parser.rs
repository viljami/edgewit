//! The statements of OpenSearch's SQL (ADR 0046, ADR 0047): `SELECT` of fields, aggregates or `*` from one index
//! expression, with `WHERE`, `GROUP BY`, `HAVING`, `ORDER BY`, `LIMIT` and `OFFSET`; `SHOW TABLES LIKE` and
//! `DESCRIBE TABLES LIKE ... [COLUMNS LIKE ...]`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/basic/>

use serde_json::{Number, Value};

use super::{
    SqlError,
    lexer::{Token, tokens},
};

mod catalog;
mod condition;

/// A statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    Select(Box<Select>),
    /// `SHOW TABLES LIKE <pattern>`, `%` and `_` as in `LIKE`.
    ShowTables(String),
    /// `DESCRIBE TABLES LIKE <pattern> [COLUMNS LIKE <pattern>]`.
    Describe {
        tables: String,
        columns: Option<String>,
    },
}

impl Statement {
    /// The index expression the statement reads, with `*` for `%` and `?` for `_` in a pattern.
    #[must_use]
    pub fn index(&self) -> String {
        match self {
            Self::Select(select) => select.index.clone(),
            Self::ShowTables(pattern)
            | Self::Describe {
                tables: pattern, ..
            } => pattern.replace('%', "*").replace('_', "?"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    pub columns: Columns,
    pub index: String,
    pub filter: Option<Condition>,
    /// `GROUP BY` fields.
    pub group: Vec<String>,
    /// `HAVING`: a condition on the columns of the grouped rows, by name or alias.
    pub having: Option<Condition>,
    pub order: Vec<Order>,
    pub limit: Option<u64>,
    pub offset: u64,
}

impl Select {
    /// Whether the statement answers grouped rows: it has `GROUP BY` or an aggregate.
    #[must_use]
    pub fn is_grouped(&self) -> bool {
        !self.group.is_empty()
            || matches!(&self.columns, Columns::Named(columns)
                if columns.iter().any(|column| matches!(column.item, Item::Aggregate(_))))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Columns {
    /// `*`: every top-level field.
    All,
    Named(Vec<Column>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub item: Item,
    pub alias: Option<String>,
}

/// What a column shows: a field, or an aggregate of the rows of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Field(String),
    Aggregate(Aggregate),
}

impl Item {
    /// The column's name: the field, or the aggregate as written (`count(*)`).
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Field(field) => field,
            Self::Aggregate(aggregate) => &aggregate.name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aggregate {
    pub function: Function,
    /// The field, or `None` for `count(*)`.
    pub field: Option<String>,
    pub distinct: bool,
    /// As written: `count(*)`, `avg(n)`, `count(DISTINCT k)`.
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

impl Function {
    fn named(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "count" => Self::Count,
            "sum" => Self::Sum,
            "avg" => Self::Avg,
            "min" => Self::Min,
            "max" => Self::Max,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// A field, an aggregate as written, or an alias.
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

/// Parses one statement.
///
/// # Errors
///
/// OpenSearch's errors: a statement that is no query, a token out of place, or an early end.
pub fn parse(sql: &str) -> Result<Statement, SqlError> {
    let read = tokens(sql).map_err(|at| {
        SqlError::parser(&sql.chars().skip(at).take(1).collect::<String>(), at + 1)
    })?;
    let mut parser = Parser {
        tokens: read,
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

/// The aggregate call `text` writes, such as `count(*)`, or `None` when it is no such call.
#[must_use]
pub fn aggregate_named(text: &str) -> Option<Aggregate> {
    let mut parser = Parser {
        tokens: tokens(text).ok()?,
        at: 0,
    };
    let aggregate = parser.aggregate().ok()??;
    (parser.at == parser.tokens.len()).then_some(aggregate)
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    at: usize,
}

impl Parser {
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
        let columns = self.columns()?;
        self.keyword("FROM")?;
        let index = self.name()?;
        let filter = if self.take_keyword("WHERE") {
            Some(self.or()?)
        } else {
            None
        };
        let mut group = Vec::new();
        if self.take_keyword("GROUP") {
            self.keyword("BY")?;
            group = self.list(Self::name)?;
        }
        let having = if self.take_keyword("HAVING") {
            Some(self.or()?)
        } else {
            None
        };
        let order = if self.take_keyword("ORDER") {
            self.keyword("BY")?;
            self.list(Self::order)?
        } else {
            Vec::new()
        };
        let (limit, offset) = self.limits()?;
        Ok(Select {
            columns,
            index,
            filter,
            group,
            having,
            order,
            limit,
            offset,
        })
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
    fn list<T>(&mut self, item: fn(&mut Self) -> Result<T, SqlError>) -> Result<Vec<T>, SqlError> {
        let mut items = vec![item(self)?];
        while self.take_symbol(",") {
            items.push(item(self)?);
        }
        Ok(items)
    }

    fn columns(&mut self) -> Result<Columns, SqlError> {
        if self.take_symbol("*") {
            return Ok(Columns::All);
        }
        self.list(Self::column).map(Columns::Named)
    }

    fn column(&mut self) -> Result<Column, SqlError> {
        let item = match self.aggregate()? {
            Some(aggregate) => Item::Aggregate(aggregate),
            None => Item::Field(self.name()?),
        };
        // `AS` is optional before an alias.
        let named = self.take_keyword("AS")
            || matches!(self.tokens.get(self.at), Some((Token::Name(word), _)) if !is_reserved(word))
            || matches!(self.tokens.get(self.at), Some((Token::Quoted(_), _)));
        let alias = if named { Some(self.name()?) } else { None };
        Ok(Column { item, alias })
    }

    fn order(&mut self) -> Result<Order, SqlError> {
        let field = self.operand()?;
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
