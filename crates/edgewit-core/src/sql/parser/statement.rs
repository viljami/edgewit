//! What a statement of SQL says, as the parser hands it on.

use serde_json::Value;

use crate::sql::expression::Expr;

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
    /// Empty without a `FROM`: the one row of a `SELECT` of values.
    pub index: String,
    pub filter: Option<Expr>,
    /// `GROUP BY` fields.
    pub group: Vec<String>,
    /// `HAVING`: a condition on the columns of the grouped rows, by name or alias.
    pub having: Option<Condition>,
    pub order: Vec<Order>,
    pub limit: Option<u64>,
    pub offset: u64,
}

impl Select {
    /// The statement `SELECT columns`, which reads no index.
    pub(super) fn of_values(columns: Columns) -> Self {
        Self {
            columns,
            index: String::new(),
            filter: None,
            group: Vec::new(),
            having: None,
            order: Vec::new(),
            limit: None,
            offset: 0,
        }
    }

    /// Whether the statement reads an index: it has a `FROM`.
    #[must_use]
    pub fn reads(&self) -> bool {
        !self.index.is_empty()
    }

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

impl Columns {
    /// Whether they are all expressions, which may read no field.
    pub(super) fn are_values(&self) -> bool {
        matches!(self, Self::Named(columns)
            if columns.iter().all(|column| matches!(column.item, Item::Expression(_))))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub item: Item,
    pub alias: Option<String>,
}

/// What a column shows: a field, an aggregate of the rows of a group, or an expression (ADR 0050).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Field(String),
    Aggregate(Aggregate),
    Expression(Expression),
}

/// A computed column: the expression, and its name as written (`upper(k)`, `n + 1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression {
    pub expr: Expr,
    pub name: String,
}

impl Item {
    /// The column's name: the field, or the aggregate or expression as written (`count(*)`).
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Field(field) => field,
            Self::Aggregate(aggregate) => &aggregate.name,
            Self::Expression(expression) => &expression.name,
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
    pub(super) fn named(name: &str) -> Option<Self> {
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
    /// As written: a field, an aggregate, an alias or an expression.
    pub field: String,
    /// The same as an expression, an aggregate by its name.
    pub expr: Expr,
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

impl Op {
    /// The operator that asks the same of the two sides changed over.
    #[must_use]
    pub fn flipped(self) -> Self {
        match self {
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
            Self::Eq | Self::Ne => self,
        }
    }

    /// The operator as written.
    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }
}
