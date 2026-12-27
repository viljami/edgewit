//! `lookup` (ADR 0409): the rows with fields of an index whose documents have the same keys.

use std::mem;

use super::{
    Column, Table, column,
    join::{WHAT, equal},
    meet::Meeting,
    names::is_of_hit,
    together::{size_of_row, widened, wider},
};
use crate::{
    ppl::command::Lookup,
    sql::{SqlError, expression::Dialect, kind::Kind, memory, rows::hash_order},
};

/// A field that a lookup adds.
struct Added {
    /// The field of the search, and that beside the rows.
    from: Column,
    to: Column,
    is_shown: bool,
    /// The type of the rows' own value, which goes first.
    own: Option<Kind>,
}

impl Table {
    /// The rows, each with the fields that `lookup` adds of each row of the first of `found` with the same keys.
    pub(super) fn looked_up(mut self, lookup: &Lookup, found: Vec<Self>) -> Result<Self, SqlError> {
        let other = found.into_iter().next().unwrap_or_else(Self::empty);
        self.unordered();
        for (own, beside) in &lookup.keys {
            other.matches_by(own)?;
            self.matches_by(beside)?;
        }
        let keys = lookup.keys.iter().cloned();
        let condition = equal(keys.map(|(own, beside)| (beside, own)));
        let meeting = Meeting::new(condition.as_ref(), &self, &other)?;
        let added = self.added(lookup, &other)?;
        let rows = mem::take(&mut self.rows);
        let taken: Vec<String> = added.iter().map(|field| field.to.name.clone()).collect();
        self.without(&taken);
        for field in &added {
            if field.is_shown {
                self.columns.push(field.to.clone());
            }
            self.available.push(field.to.clone());
        }
        let mut held = memory::Kept::default();
        meeting.each(rows, &other.rows, |row, met| {
            let met = met
                .unwrap_or_default()
                .iter()
                .map(|at| Some(&other.rows[*at]));
            let met: Vec<_> = if met.len() == 0 {
                vec![None]
            } else {
                met.collect()
            };
            for beside in met {
                let mut both = row.clone();
                for field in &added {
                    let own = both.remove(&field.to.name).unwrap_or_default();
                    let more = || {
                        let value = beside.and_then(|beside| beside.get(&field.from.name));
                        widened(
                            value.cloned().unwrap_or_default(),
                            &field.from.kind,
                            &field.to.kind,
                        )
                    };
                    let value = match &field.own {
                        Some(kind) if !own.is_null() => widened(own, kind, &field.to.kind),
                        _ => more(),
                    };
                    both.insert(field.to.name.clone(), value);
                }
                held.grew(size_of_row(&both), WHAT, Dialect::Ppl)?;
                self.rows.push(both);
            }
            Ok(())
        })?;
        Ok(self)
    }

    /// What `lookup` adds of the fields of `other`, in the plugin's order.
    fn added(&self, lookup: &Lookup, other: &Self) -> Result<Vec<Added>, SqlError> {
        let is_key = |name: &str| lookup.keys.iter().any(|(own, _)| own == name);
        let pairs: Vec<(Column, String)> = if lookup.outputs.is_empty() {
            let every = other.available.iter();
            every
                .filter(|field| !is_of_hit(&field.name) && !is_key(&field.name))
                .map(|field| (field.clone(), field.name.clone()))
                .collect()
        } else {
            for (from, _) in &lookup.outputs {
                other.matches_by(from)?;
            }
            // Of a field that is named twice, the last name counts.
            let mut names: Vec<String> = lookup
                .outputs
                .iter()
                .map(|(from, _)| from.clone())
                .collect();
            names.sort();
            names.dedup();
            hash_order(names)
                .into_iter()
                .filter_map(|from| {
                    let (_, to) = lookup.outputs.iter().rfind(|(name, _)| *name == from)?;
                    Some((other.field(&from).ok()?, to.clone()))
                })
                .collect()
        };
        let mut added = Vec::new();
        let mut filled = Vec::new();
        for (from, to) in pairs {
            let own = self.field(&to).ok().filter(|_| lookup.fills);
            let is_shown = !lookup.outputs.is_empty()
                || other.columns.iter().any(|shown| shown.name == from.name);
            let kind = match &own {
                Some(own) => wider(&to, &own.kind, &from.kind)?,
                None => from.kind.clone(),
            };
            let field = Added {
                from,
                to: column(to, kind),
                is_shown,
                own: own.map(|own| own.kind),
            };
            if field.own.is_some() {
                filled.push(field);
            } else {
                added.push(field);
            }
        }
        let order = hash_order(filled.iter().map(|field| field.to.name.clone()).collect());
        filled.sort_by_key(|field| order.iter().position(|name| *name == field.to.name));
        added.extend(filled);
        Ok(added)
    }
}

#[cfg(test)]
mod tests;
