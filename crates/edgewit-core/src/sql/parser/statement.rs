//! What a statement of SQL says, as the parser hands it on.

use crate::sql::expression::{Expr, Join};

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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Select {
    /// Whether rows that are the same are answered once.
    pub distinct: bool,
    pub columns: Columns,
    /// Empty without a `FROM`: the one row of a `SELECT` of values.
    pub index: String,
    pub filter: Option<Expr>,
    /// What `GROUP BY` tells rows apart by.
    pub group: Vec<Expr>,
    /// `HAVING`: a condition on the grouped rows.
    pub having: Option<Expr>,
    pub order: Vec<Order>,
    pub limit: Option<u64>,
    pub offset: u64,
}

impl Select {
    /// The statement `SELECT columns`, which reads no index.
    pub(super) fn of_values(columns: Columns) -> Self {
        Self {
            columns,
            ..Self::default()
        }
    }

    /// The statement with a `HAVING` that has no groups to choose from as a part of the `WHERE`.
    pub(super) fn filtered(mut self) -> Self {
        if !self.is_grouped()
            && let Some(having) = self.having.take()
        {
            self.filter = Some(match self.filter {
                Some(filter) => Expr::Join(Join::And, Box::new(filter), Box::new(having)),
                None => having,
            });
        }
        self
    }

    /// Whether the statement reads an index: it has a `FROM`.
    #[must_use]
    pub fn reads(&self) -> bool {
        !self.index.is_empty()
    }

    /// Whether the statement answers grouped rows: it has `DISTINCT`, `GROUP BY` or an aggregate.
    #[must_use]
    pub fn is_grouped(&self) -> bool {
        self.distinct
            || !self.group.is_empty()
            || self.columns.have_aggregate()
            || self.having.iter().any(Expr::has_aggregate)
            || self.order.iter().any(|order| order.expr.has_aggregate())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Columns {
    /// `*`: every top-level field.
    #[default]
    All,
    Named(Vec<Column>),
}

impl Columns {
    /// Whether they are all expressions, which may read no field.
    pub(super) fn are_values(&self) -> bool {
        matches!(self, Self::Named(columns)
            if columns.iter().all(|column| matches!(column.item, Item::Expression(_))))
            && !self.have_aggregate()
    }

    fn have_aggregate(&self) -> bool {
        matches!(self, Self::Named(columns)
            if columns.iter().any(|column| column.item.expr().has_aggregate()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub item: Item,
    pub alias: Option<String>,
}

/// What a column shows: a field, or an expression (ADR 0050), an aggregate too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Field(String),
    Expression(Expression),
}

/// A computed column: the expression, and its name as written (`upper(k)`, `count(*)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression {
    pub expr: Expr,
    pub name: String,
}

impl Item {
    /// The column's name: the field, or the expression as written (`count(*)`).
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Field(field) => field,
            Self::Expression(expression) => &expression.name,
        }
    }

    /// What the column shows, as an expression.
    #[must_use]
    pub fn expr(&self) -> Expr {
        match self {
            Self::Field(name) => Expr::Field(name.clone()),
            Self::Expression(expression) => expression.expr.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// As written: a field, an alias or an expression.
    pub field: String,
    /// The same as an expression.
    pub expr: Expr,
    pub ascending: bool,
    /// Whether rows without the field come first: by default first ascending and last descending.
    pub nulls_first: bool,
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
