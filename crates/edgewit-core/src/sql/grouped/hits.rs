//! Groups from the hits themselves, one by one: for keys, conditions and aggregates that a search cannot count.

use serde_json::{Value, json};

use super::{Grouping, Groups};
use crate::{
    mapping::Mappings,
    sql::{
        SqlError,
        expression::{Context, Expr},
        filter::Filter,
        rows::{Column, Computed},
    },
};

/// What is read of each hit.
#[derive(Debug, Clone)]
pub struct Hits {
    fields: Vec<Column>,
    rest: Vec<Computed>,
}

impl Hits {
    /// What `grouping` reads of the hits that `filter` finds on an index with `mappings`, and the search for them.
    #[must_use]
    pub fn new(grouping: &Grouping, filter: Filter, mappings: &Mappings) -> (Self, Value) {
        let mut names = Vec::new();
        let aggregates = grouping.calls.iter().map(|call| &call.aggregate);
        let parts = aggregates.flat_map(|aggregate| {
            let argument = aggregate.argument.iter();
            argument.chain(&aggregate.filter)
        });
        for expr in grouping.keys.iter().map(|(key, _)| key).chain(parts) {
            Expr::fields(expr, &mut names);
        }
        names.sort();
        names.dedup();
        let fields = names
            .into_iter()
            .filter_map(|name| Column::of_field(name, mappings))
            .collect();
        let body = json!({"query": filter.query, "sort": ["_doc"]});
        let rest = filter.rest;
        (Self { fields, rest }, body)
    }

    /// Adds the hits with `sources` that meet the condition to `groups`.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed, and more groups than the node has memory for.
    pub fn add(
        &self,
        grouping: &Grouping,
        groups: &mut Groups,
        (sources, context): (&[Value], &Context),
    ) -> Result<(), SqlError> {
        for source in sources {
            let mut is_met = true;
            for condition in &self.rest {
                is_met = is_met && condition.is_met(source, context)?;
            }
            if is_met {
                let read = |name: &str| {
                    let field = self.fields.iter().find(|field| field.name == name);
                    field.map_or(Value::Null, |field| field.read(source))
                };
                grouping.add(groups, context, &read)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
