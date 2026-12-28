//! What the names of a statement stand for among its tables: `e.k` is the field `k` of the table `e`, and `k` that of the one
//! table that has it. The answer names a field by its table (`e.k`), and by its own name where there is one table.

use std::collections::HashMap;

use super::Place;
use crate::{
    mapping::Mappings,
    sql::{
        SqlError,
        expression::Expr,
        kind::Kind,
        parser::{Column, Columns, Item, Order, Select, Table},
        rows::{every, field_kind, hash_order},
    },
};

/// The fields of a table.
#[derive(Debug, Clone)]
pub enum Schema {
    /// The mappings of the indices as one, and those of each.
    Index(Box<Mappings>, Vec<Mappings>),
    /// The columns of a `SELECT`, by name.
    Rows(Vec<(String, Kind)>),
}

impl Schema {
    /// The type of the field `name`, `None` where the table does not have it.
    fn kind(&self, name: &str) -> Result<Option<Kind>, SqlError> {
        match self {
            Self::Index(mappings, _) => Ok(field_kind(name, mappings).ok().map(Kind::from)),
            Self::Rows(columns) => {
                let mut found = columns.iter().filter(|(column, _)| column == name);
                let kind = found.next().map(|(_, kind)| kind.clone());
                if found.next().is_some() {
                    return Err(SqlError::ambiguous(name));
                }
                Ok(kind)
            }
        }
    }

    /// The names that `*` stands for.
    fn every(&self) -> Vec<String> {
        match self {
            Self::Index(mappings, _) => hash_order(mappings.properties.keys().cloned().collect()),
            Self::Rows(columns) => columns.iter().map(|(name, _)| name.clone()).collect(),
        }
    }

    /// Where a row has the field `name`: at the place of its column, or in the order in which the statement names it.
    fn column(&self, name: &str) -> Option<usize> {
        match self {
            Self::Index(..) => None,
            Self::Rows(columns) => columns.iter().position(|(column, _)| column == name),
        }
    }
}

/// Tables, each with its fields that the statement names.
type Named = Vec<(Schema, Vec<String>)>;

/// The names of a statement, resolved one after another.
pub(super) struct Names<'a> {
    tables: &'a [Table],
    schemas: Vec<Schema>,
    /// The fields of each table that the statement names.
    fields: Vec<Vec<String>>,
    places: HashMap<String, Place>,
}

impl<'a> Names<'a> {
    pub fn new(tables: &'a [Table], schemas: Vec<Schema>) -> Self {
        let fields = schemas
            .iter()
            .map(|schema| match schema {
                Schema::Index(..) => Vec::new(),
                Schema::Rows(_) => schema.every(),
            })
            .collect();
        Self {
            tables,
            schemas,
            fields,
            places: HashMap::new(),
        }
    }

    /// Where each name is, and the tables with the fields that the statement names.
    pub fn places(self) -> (HashMap<String, Place>, Named) {
        (
            self.places,
            self.schemas.into_iter().zip(self.fields).collect(),
        )
    }

    /// The name that the answer shows for `written`.
    fn name(&mut self, written: &str) -> Result<String, SqlError> {
        let mut found = None;
        for (at, table) in self.tables.iter().enumerate() {
            let own = written
                .strip_prefix(table.name.as_str())
                .and_then(|rest| rest.strip_prefix('.'));
            for field in own.into_iter().chain([written]) {
                let Some(kind) = self.schemas[at].kind(field)? else {
                    continue;
                };
                // The field of a table that is named goes before one with a dot in its name.
                let is_named = own == Some(field);
                match &found {
                    Some((_, _, _, true)) if !is_named => {}
                    Some((_, _, _, before)) if *before == is_named => {
                        return Err(SqlError::ambiguous(written));
                    }
                    _ => found = Some((at, field.to_owned(), kind, is_named)),
                }
                break;
            }
        }
        let (table, field, kind, _) = found.ok_or_else(|| SqlError::unknown_field(written))?;
        let name = self.shown(table, &field);
        if !self.places.contains_key(&name) {
            let column = self.schemas[table].column(&field).unwrap_or_else(|| {
                self.fields[table].push(field);
                self.fields[table].len() - 1
            });
            let place = Place {
                table,
                column,
                kind,
            };
            self.places.insert(name.clone(), place);
        }
        Ok(name)
    }

    /// What the answer names the field `field` of `table`.
    fn shown(&self, table: usize, field: &str) -> String {
        match self.tables {
            [_] => field.to_owned(),
            tables => format!("{}.{field}", tables[table].shown),
        }
    }

    /// `expr` with the names that the answer shows.
    pub fn resolved(&mut self, expr: &Expr) -> Result<Expr, SqlError> {
        let mut written = Vec::new();
        expr.fields(&mut written);
        let mut names = HashMap::new();
        for name in written {
            let shown = self.name(&name)?;
            names.insert(name, shown);
        }
        Ok(expr.replaced(&|part| match part {
            Expr::Field(name) => names.get(name).cloned().map(Expr::Field),
            _ => None,
        }))
    }

    /// `select` with the names that the answer shows, `*` and `e.*` as the fields they stand for.
    pub fn select(&mut self, select: &Select) -> Result<Select, SqlError> {
        let mut columns = Vec::new();
        match &select.columns {
            Columns::All => {
                for table in 0..self.tables.len() {
                    self.every(table, &mut columns)?;
                }
            }
            Columns::Named(named) => {
                for column in named {
                    if column.is_every() {
                        for table in 0..self.tables.len() {
                            self.every(table, &mut columns)?;
                        }
                        continue;
                    }
                    let of_table = match &column.item {
                        Item::Field(name) => self.whole(name),
                        Item::Expression(_) => None,
                    };
                    if let Some(table) = of_table {
                        self.every(table, &mut columns)?;
                        continue;
                    }
                    let item = match &column.item {
                        Item::Field(name) => Item::Field(self.name(name)?),
                        Item::Expression(expression) => {
                            let mut expression = expression.clone();
                            expression.expr = self.resolved(&expression.expr)?;
                            Item::Expression(expression)
                        }
                    };
                    let alias = column.alias.clone();
                    columns.push(Column { item, alias });
                }
            }
        }
        let filter = select.filter.as_ref();
        let having = select.having.as_ref();
        Ok(Select {
            columns: Columns::Named(columns),
            filter: filter.map(|expr| self.resolved(expr)).transpose()?,
            group: select
                .group
                .iter()
                .map(|expr| self.resolved(expr))
                .collect::<Result<_, _>>()?,
            having: having.map(|expr| self.resolved(expr)).transpose()?,
            order: select
                .order
                .iter()
                .map(|order| {
                    Ok(Order {
                        expr: self.resolved(&order.expr)?,
                        ..order.clone()
                    })
                })
                .collect::<Result<_, SqlError>>()?,
            ..select.clone()
        })
    }

    /// The table all of whose fields `name` asks for: `e.*`.
    fn whole(&self, name: &str) -> Option<usize> {
        let name = name.strip_suffix(".*")?;
        self.tables.iter().position(|table| table.name == name)
    }

    /// Adds every field of `table` to `columns`.
    fn every(&mut self, table: usize, columns: &mut Vec<Column>) -> Result<(), SqlError> {
        let fields = match (&self.schemas[table], self.tables) {
            // As where the search gives the answer.
            (Schema::Index(mappings, _), [_]) => every(mappings),
            (schema, _) => schema.every(),
        };
        for field in fields {
            let written = match self.tables {
                [_] => field,
                tables => format!("{}.{field}", tables[table].name),
            };
            columns.push(Column {
                item: Item::Field(self.name(&written)?),
                alias: None,
            });
        }
        Ok(())
    }
}
