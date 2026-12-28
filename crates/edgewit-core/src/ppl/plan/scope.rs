//! What the names of a query stand for after `eval`, `rename` and `fields`, so that a `stats` after them can still be
//! counted by the search.

use crate::{
    ppl::{command::Command, field_not_found},
    sql::{
        SqlError,
        expression::{Expr, Join},
        parser::{Column, Columns, Expression, Item, Select},
    },
};

/// How many parts an expression may have to stand in the place of its name: one that names another twice doubles it.
const LONGEST: usize = 200;

/// The names after some commands.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    /// What each new name stands for, on the fields of the index.
    set: Vec<(String, Expr)>,
    /// The fields of the index that went by another name.
    gone: Vec<String>,
    /// The names that are left, after `fields`.
    only: Option<Vec<String>>,
    /// The conditions of the rows, on the fields of the index.
    pub filter: Option<Expr>,
}

impl Scope {
    /// Follows `command`; `false` where the names or the rows after it are not known here.
    pub fn follow(&mut self, command: &Command) -> Result<bool, SqlError> {
        match command {
            Command::Where(condition) => {
                let condition = self.on_index(condition)?;
                self.filter = Some(match self.filter.take() {
                    Some(before) => Expr::Join(Join::And, Box::new(before), Box::new(condition)),
                    None => condition,
                });
            }
            Command::Eval(assignments) => {
                for (name, expr) in assignments {
                    let expr = self.on_index(expr)?;
                    if expr.size() > LONGEST {
                        return Ok(false);
                    }
                    self.put(name, expr);
                }
            }
            Command::Rename(pairs) if !pairs.iter().any(|(from, _)| from.contains('*')) => {
                for (from, to) in pairs {
                    let expr = self.on_index(&Expr::Field(from.clone()))?;
                    self.set.retain(|(name, _)| name != from);
                    self.gone.push(from.clone());
                    if let Some(only) = &mut self.only {
                        only.retain(|name| name != from);
                    }
                    self.put(to, expr);
                }
            }
            Command::Fields {
                exclude: false,
                names,
            } if !names.iter().any(|name| name.contains('*')) => {
                for name in names {
                    self.on_index(&Expr::Field(name.clone()))?;
                }
                self.only = Some(names.clone());
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn put(&mut self, name: &str, expr: Expr) {
        self.set.retain(|(known, _)| known != name);
        self.set.push((name.to_owned(), expr));
        if let Some(only) = &mut self.only {
            only.push(name.to_owned());
        }
    }

    /// `expr` on the fields of the index.
    fn on_index(&self, expr: &Expr) -> Result<Expr, SqlError> {
        let mut names = Vec::new();
        expr.fields(&mut names);
        for name in &names {
            let is_set = self.set.iter().any(|(known, _)| known == name);
            let is_left = self.only.as_ref().is_none_or(|only| only.contains(name));
            if !is_left || !is_set && self.gone.contains(name) {
                let unnamed = match expr {
                    Expr::Aggregate(aggregate) => aggregate.unnamed(name),
                    _ => None,
                };
                return Err(unnamed.unwrap_or_else(|| field_not_found(name)));
            }
        }
        Ok(expr.replaced(&|part| match part {
            Expr::Field(name) => {
                let set = self.set.iter().find(|(known, _)| known == name);
                set.map(|(_, expr)| expr.clone())
            }
            _ => None,
        }))
    }

    /// `select`, of a `stats`, on the fields of the index: its columns keep the names they have.
    pub fn select(&self, select: &Select) -> Result<Select, SqlError> {
        let columns = match &select.columns {
            Columns::All => Columns::All,
            Columns::Named(columns) => Columns::Named(
                columns
                    .iter()
                    .map(|column| {
                        let expr = self.on_index(&column.item.expr())?;
                        let name = column.item.name().to_owned();
                        Ok(Column {
                            item: Item::Expression(Expression { expr, name }),
                            alias: column.alias.clone(),
                        })
                    })
                    .collect::<Result<_, SqlError>>()?,
            ),
        };
        let on_index = |expr: &Expr| self.on_index(expr);
        Ok(Select {
            columns,
            group: select
                .group
                .iter()
                .map(on_index)
                .collect::<Result<_, _>>()?,
            having: select.having.as_ref().map(on_index).transpose()?,
            filter: self.filter.clone(),
            ..select.clone()
        })
    }
}

#[cfg(test)]
mod tests;
