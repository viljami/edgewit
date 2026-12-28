//! `join` (ADR 0409): the rows with those of another search that they meet.

use std::mem;

use serde_json::{Map, Value};

use super::{
    Alias, Column, Table, column, free,
    meet::{LEFT, Meeting, RIGHT},
    names::is_of_hit,
    together::size_of_row,
};
use crate::{
    ppl::{
        command::{Join, Kept, On, named::renamed},
        field_not_found, illegal,
    },
    sql::{
        SqlError,
        expression::{self, Dialect, Expr},
        memory,
        parser::Op,
    },
};

/// What the memory of a join is called in the error of too much of it.
pub(super) const WHAT: &str = "PPL join";

/// A field of the search, and what it is called beside the rows.
type Named = (String, Column);

/// `a = b` for each of `pairs`, a field of the rows and one of the search.
pub(super) fn equal(pairs: impl Iterator<Item = (String, String)>) -> Option<Expr> {
    pairs
        .map(|(left, right)| {
            let side = |side: char, name: String| Box::new(Expr::Field(format!("{side}{name}")));
            Expr::Compare(Op::Eq, side(LEFT, left), side(RIGHT, right))
        })
        .reduce(|before, next| Expr::Join(expression::Join::And, Box::new(before), Box::new(next)))
}

/// `row` with the fields `beside` of `other`, a row of the search.
fn beside_row(
    mut row: Map<String, Value>,
    beside: &[Named],
    other: &Map<String, Value>,
) -> Map<String, Value> {
    for (from, field) in beside {
        if let Some(value) = other.get(from) {
            row.insert(field.name.clone(), value.clone());
        }
    }
    row
}

impl Table {
    /// The names that both tables have, those of the hits aside.
    fn shared(&self, other: &Self) -> Vec<String> {
        let names = self.available.iter().map(|field| &field.name);
        names
            .filter(|name| !is_of_hit(name) && other.has(name))
            .cloned()
            .collect()
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.available.iter().any(|field| field.name == name)
    }

    /// Checks that the table has the field `name` to match by.
    pub(super) fn matches_by(&self, name: &str) -> Result<(), SqlError> {
        if self.has(name) {
            return Ok(());
        }
        let names: Vec<&str> = self
            .available
            .iter()
            .map(|field| field.name.as_str())
            .filter(|name| !is_of_hit(name))
            .collect();
        Err(illegal(format!(
            "field [{name}] not found; input fields are: [{}]",
            names.join(", ")
        )))
    }

    /// The rows with those of the first of `found` that `join` gives each.
    pub(super) fn joined(mut self, join: &Join, found: Vec<Self>) -> Result<Self, SqlError> {
        let mut other = found.into_iter().next().unwrap_or_else(Self::empty);
        self.unordered();
        other.unordered();
        if let Some(name) = &join.left {
            let fields = self.own_names();
            let name = name.clone();
            self.aliases.push(Alias { name, fields });
        }
        let name = join
            .right
            .clone()
            .or_else(|| other.aliases.first().map(|alias| alias.name.clone()));
        let shared = self.shared(&other);
        let condition = self.condition(join, &other, &shared)?;
        let meeting = Meeting::new(condition.as_ref(), &self, &other)?;
        if let (Some(most), Some(condition)) = (join.most, &condition) {
            other = other.first_by(condition, most)?;
        }
        if matches!(join.kept, Kept::Matched | Kept::Unmatched) {
            return self.kept(&meeting.any(), &other, join.kept == Kept::Matched);
        }
        // Of a name that both have, one is shown, or the search's under its own name with the table before it.
        let (mut gone, mut left_out) = (Vec::new(), Vec::new());
        match &join.on {
            On::Fields {
                overwrites: true, ..
            } => gone = shared,
            On::Fields { .. } => left_out = shared,
            _ => {}
        }
        let mut taken = self.available.clone();
        let mut beside: Vec<Named> = Vec::new();
        for field in mem::take(&mut other.available) {
            if is_of_hit(&field.name) || left_out.contains(&field.name) {
                continue;
            }
            let name = match &name {
                Some(table) if self.has(&field.name) && !gone.contains(&field.name) => {
                    free(&format!("{table}.{}", field.name), &taken)
                }
                _ if gone.contains(&field.name) => field.name.clone(),
                _ => free(&field.name, &taken),
            };
            let shown = column(name, field.kind);
            taken.push(shown.clone());
            beside.push((field.name, shown));
        }
        let rows = mem::take(&mut self.rows);
        self.without(&gone);
        self.beside_names(&beside, &other.columns, name);
        let mut held = memory::Kept::default();
        let mut are_met = vec![false; other.rows.len()];
        meeting.each(rows, &other.rows, |mut row, met| {
            row.retain(|name, _| !gone.contains(name));
            let mut push = |row: Map<String, Value>| {
                held.grew(size_of_row(&row), WHAT, Dialect::Ppl)?;
                self.rows.push(row);
                Ok::<_, SqlError>(())
            };
            let met = met.unwrap_or_default();
            for at in met {
                are_met[*at] = true;
                push(beside_row(row.clone(), &beside, &other.rows[*at]))?;
            }
            if met.is_empty() && matches!(join.kept, Kept::Left | Kept::Full) {
                push(row)?;
            }
            Ok(())
        })?;
        if matches!(join.kept, Kept::Right | Kept::Full) {
            let alone = other.rows.iter().zip(are_met).filter(|(_, is_met)| !is_met);
            for (row, _) in alone {
                let row = beside_row(Map::new(), &beside, row);
                held.grew(size_of_row(&row), WHAT, Dialect::Ppl)?;
                self.rows.push(row);
            }
        }
        Ok(self)
    }

    /// The condition of `join` with the rows of `other`, each field with its side before it; `None` where every row meets
    /// every other.
    fn condition(
        &self,
        join: &Join,
        other: &Self,
        shared: &[String],
    ) -> Result<Option<Expr>, SqlError> {
        Ok(match &join.on {
            On::Condition(condition) => {
                let names = (join.left.as_deref(), join.right.as_deref());
                Some(self.sided(condition, other, names)?)
            }
            On::Same(names) | On::Fields { names, .. } => {
                for name in names {
                    other.matches_by(name)?;
                    self.matches_by(name)?;
                }
                let names = if names.is_empty() { shared } else { names };
                equal(names.iter().map(|name| (name.clone(), name.clone())))
            }
        })
    }

    /// The first `most` rows of a search with the same values in the fields that `condition` reads of it.
    fn first_by(self, condition: &Expr, most: u64) -> Result<Self, SqlError> {
        let mut fields = Vec::new();
        condition.fields(&mut fields);
        let own = fields.iter().filter_map(|name| name.strip_prefix(RIGHT));
        let own: Vec<String> = own.map(str::to_owned).collect();
        if own.is_empty() {
            return Ok(self);
        }
        self.dedup(most, &own, false, false)
    }

    /// The rows that meet one of `other`, or where `is_met` is not set, those that meet none.
    fn kept(mut self, meeting: &Meeting, other: &Self, is_met: bool) -> Result<Self, SqlError> {
        let mut kept = Vec::new();
        meeting.each(mem::take(&mut self.rows), &other.rows, |row, met| {
            // A row without a value to match by is neither, as in the plugin.
            if met.map(<[usize]>::is_empty) == Some(!is_met) {
                kept.push(row);
            }
            Ok(())
        })?;
        self.rows = kept;
        Ok(self)
    }

    /// The names that the fields have, each with itself.
    pub(super) fn own_names(&self) -> Vec<(String, String)> {
        let names = self.available.iter().map(|field| field.name.clone());
        names.map(|name| (name.clone(), name)).collect()
    }

    /// Takes the columns `gone` away, not their values.
    pub(super) fn without(&mut self, gone: &[String]) {
        for fields in [&mut self.columns, &mut self.available] {
            fields.retain(|field| !gone.contains(&field.name));
        }
        for alias in &mut self.aliases {
            alias.fields.retain(|(_, name)| !gone.contains(name));
        }
    }

    /// Adds the fields `beside`, those of `shown` as columns, which `table` may stand before.
    fn beside_names(&mut self, beside: &[Named], shown: &[Column], table: Option<String>) {
        for (from, field) in beside {
            if shown.iter().any(|column| column.name == *from) {
                self.columns.push(field.clone());
            }
            self.available.push(field.clone());
        }
        let fields = beside
            .iter()
            .map(|(from, field)| (from.clone(), field.name.clone()));
        self.aliases.extend(table.map(|name| Alias {
            name,
            fields: fields.collect(),
        }));
    }

    /// `condition` with the side before each of its fields.
    fn sided(
        &self,
        condition: &Expr,
        other: &Self,
        (left, right): (Option<&str>, Option<&str>),
    ) -> Result<Expr, SqlError> {
        let mut fields = Vec::new();
        condition.fields(&mut fields);
        let mut sides = Vec::new();
        for field in fields {
            // An alias that the join gives goes before a field that is called so.
            let of_join = |alias: Option<&str>, table: &Self| {
                let own = field.strip_prefix(alias?)?.strip_prefix('.')?;
                table.has(own).then(|| own.to_owned())
            };
            let found = if let Some(own) = of_join(right, other) {
                format!("{RIGHT}{own}")
            } else if let Some(own) = of_join(left, self) {
                format!("{LEFT}{own}")
            } else {
                match (self.has(&field), other.has(&field)) {
                    (true, true) => return Err(illegal(format!("Ambiguous field: {field}"))),
                    (true, false) => format!("{LEFT}{field}"),
                    (false, true) => format!("{RIGHT}{field}"),
                    (false, false) => match (self.known(&field), other.known(&field)) {
                        (Some(own), _) => format!("{LEFT}{own}"),
                        (None, Some(own)) => format!("{RIGHT}{own}"),
                        (None, None) => return Err(field_not_found(&field)),
                    },
                }
            };
            sides.push((field, found));
        }
        Ok(renamed(condition, &|name| {
            let found = sides.iter().find(|(field, _)| field == name);
            found.map(|(_, sided)| sided.clone())
        }))
    }
}

#[cfg(test)]
mod tests;
