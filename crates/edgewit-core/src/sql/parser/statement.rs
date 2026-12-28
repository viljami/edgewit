//! What a statement of SQL says, as the parser hands it on.

use super::{Source, Table, fold::folded};
use crate::sql::{
    SqlError,
    expression::{Expr, Join},
};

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
    /// Every index expression the statement reads, with `*` for `%` and `?` for `_` in a pattern.
    #[must_use]
    pub fn indices(&self) -> Vec<String> {
        match self {
            Self::Select(select) => {
                let mut found = Vec::new();
                select.indices(&mut found);
                found
            }
            Self::ShowTables(pattern)
            | Self::Describe {
                tables: pattern, ..
            } => vec![pattern.replace('%', "*").replace('_', "?")],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Select {
    /// Whether rows that are the same are answered once.
    pub distinct: bool,
    pub columns: Columns,
    /// The one index expression it reads. Empty with [`tables`](Self::tables), and without a `FROM`: the one row of a
    /// `SELECT` of values.
    pub index: String,
    /// What it joins, or the `SELECT` whose rows it reads.
    pub tables: Vec<Table>,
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

    /// The statement with the one index that it reads as [`index`](Self::index), also through a `SELECT`.
    pub(super) fn read(mut self) -> Result<Self, SqlError> {
        let [table] = self.tables.as_mut_slice() else {
            return Ok(self);
        };
        match &mut table.source {
            Source::Index(index) => {
                self.index = std::mem::take(index);
                self.tables.clear();
                Ok(self)
            }
            Source::Select(inner) => {
                let inner = inner.clone();
                Ok(folded(&self, &inner)?.unwrap_or(self))
            }
        }
    }

    /// The statement with its one index as a table, whose rows are read before the statement is answered from them.
    #[must_use]
    pub fn as_table(&self) -> Self {
        let mut select = self.clone();
        let index = std::mem::take(&mut select.index);
        select.tables = vec![Table::of_index(index)];
        select
    }

    /// What a statement around this one names the column `name` by: a field of a join without its table (`e.k` is `k`).
    #[must_use]
    pub fn outer_name<'a>(&self, name: &'a str) -> &'a str {
        let mut fields = self.tables.iter().filter(|_| self.tables.len() > 1);
        fields
            .find_map(|table| name.strip_prefix(table.shown.as_str())?.strip_prefix('.'))
            .unwrap_or(name)
    }

    /// Whether the statement has a `FROM`.
    #[must_use]
    pub fn reads(&self) -> bool {
        !self.index.is_empty() || !self.tables.is_empty()
    }

    /// Adds every index expression that the statement reads, those of its subqueries too, to `found`.
    pub fn indices(&self, found: &mut Vec<String>) {
        if !self.index.is_empty() {
            found.push(self.index.clone());
        }
        for table in &self.tables {
            match &table.source {
                Source::Index(index) => found.push(index.clone()),
                Source::Select(select) => select.indices(found),
            }
        }
        let mut subqueries = self.subqueries();
        while let Some(subquery) = subqueries.pop() {
            match subquery {
                Expr::Select(select) | Expr::Exists(select) => select.indices(found),
                Expr::InSelect(value, select) => {
                    select.indices(found);
                    value.subqueries(&mut subqueries);
                }
                _ => {}
            }
        }
    }

    /// The parts of its expressions that are answered by a `SELECT` of their own.
    #[must_use]
    pub fn subqueries(&self) -> Vec<&Expr> {
        let columns = match &self.columns {
            Columns::All => &[][..],
            Columns::Named(columns) => columns,
        };
        let columns = columns.iter().filter_map(|column| match &column.item {
            Item::Field(_) => None,
            Item::Expression(expression) => Some(&expression.expr),
        });
        let exprs = columns
            .chain(self.tables.iter().filter_map(|table| table.on.as_ref()))
            .chain(&self.filter)
            .chain(&self.group)
            .chain(&self.having)
            .chain(self.order.iter().map(|order| &order.expr));
        let mut found = Vec::new();
        for expr in exprs {
            expr.subqueries(&mut found);
        }
        found
    }

    /// The statement with what `other` gives for a part of its expressions in the place of that part.
    #[must_use]
    pub fn replaced(&self, other: &dyn Fn(&Expr) -> Option<Expr>) -> Self {
        let of = |expr: &Expr| expr.replaced(other);
        let mut select = self.clone();
        if let Columns::Named(columns) = &mut select.columns {
            for column in columns {
                if let Item::Expression(expression) = &mut column.item {
                    expression.expr = of(&expression.expr);
                }
            }
        }
        for table in &mut select.tables {
            table.on = table.on.as_ref().map(of);
        }
        select.filter = select.filter.as_ref().map(of);
        select.having = select.having.as_ref().map(of);
        select.group = select.group.iter().map(of).collect();
        for order in &mut select.order {
            order.expr = of(&order.expr);
        }
        select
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
    /// Those that are named, none for `*`.
    #[must_use]
    pub fn named(&self) -> &[Column] {
        match self {
            Self::All => &[],
            Self::Named(columns) => columns,
        }
    }

    /// Each column, with the fields `every` gives in the place of `*`.
    #[must_use]
    pub fn each(&self, every: impl Fn() -> Vec<String>) -> Vec<Column> {
        let all = || every().into_iter().map(Column::of_field);
        match self {
            Self::All => all().collect(),
            Self::Named(columns) => {
                let mut each = Vec::new();
                for column in columns {
                    if column.is_every() {
                        each.extend(all());
                    } else {
                        each.push(column.clone());
                    }
                }
                each
            }
        }
    }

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

/// The field that stands for all of them where other columns come after `*`.
const EVERY: &str = "*";

impl Column {
    /// `*` before other columns.
    pub(super) fn every() -> Self {
        Self::of_field(EVERY.to_owned())
    }

    /// The field `name` as it is.
    fn of_field(name: String) -> Self {
        Self {
            item: Item::Field(name),
            alias: None,
        }
    }

    /// Whether the column stands for all fields.
    #[must_use]
    pub fn is_every(&self) -> bool {
        matches!(&self.item, Item::Field(name) if name == EVERY)
    }

    /// What a statement around this one names the column by: its alias, or what it shows.
    #[must_use]
    pub fn name(&self) -> &str {
        self.alias.as_deref().unwrap_or(self.item.name())
    }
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

impl Order {
    /// The other way around, rows without the field included.
    #[must_use]
    pub fn reversed(&self) -> Self {
        Self {
            ascending: !self.ascending,
            nulls_first: !self.nulls_first,
            ..self.clone()
        }
    }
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
