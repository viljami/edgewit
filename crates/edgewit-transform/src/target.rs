//! The index a transform writes to.

use std::collections::BTreeSet;

use edgewit_core::{
    fields,
    mapping::{FieldType, Mappings},
};
use serde_json::{Map, Value, json};

use crate::{
    definition::Definition,
    group::{Group, Kind},
};

/// Why the documents of the index `name` with `mappings` cannot be grouped as `transform` says, if so.
pub fn issues<'a>(
    transform: &'a Definition,
    name: &'a str,
    mappings: &'a Mappings,
) -> impl Iterator<Item = String> + 'a {
    let is_missing = |group: &&Group| {
        !fields::lookup(mappings, &group.source).is_some_and(|field| group.fits(field))
    };
    transform
        .groups
        .iter()
        .filter(is_missing)
        .map(move |group| {
            format!(
                "Cannot find field [{}] that can be grouped as [{}] in [{name}].",
                group.source,
                group.name()
            )
        })
}

/// The fields of the target whose values are times: groups by the values of a date, and aggregations of one. Groups by
/// ranges of time are not among them, as in OpenSearch: a format can make anything of them.
#[must_use]
pub fn dates(transform: &Definition, source: &Mappings) -> BTreeSet<String> {
    let is_date = |field: &str| {
        let found = fields::lookup(source, field);
        matches!(found, Some(FieldType::Date(_) | FieldType::DateNanos(_)))
    };
    let groups = transform
        .groups
        .iter()
        .filter(|group| matches!(group.kind, Kind::Terms) && is_date(&group.source))
        .map(|group| group.target.clone());
    let aggregations = transform.aggregations.iter().filter(|(_, aggregation)| {
        ["min", "max", "avg"]
            .iter()
            .filter_map(|kind| aggregation[*kind]["field"].as_str())
            .any(is_date)
    });
    groups
        .chain(aggregations.map(|(name, _)| name.clone()))
        .collect()
}

/// The request that creates the target.
#[must_use]
pub fn body(dates: &BTreeSet<String>) -> Value {
    let mut properties = Map::new();
    for path in dates {
        let field = json!({"type": "date", "format": "strict_date_optional_time||epoch_millis"});
        properties.insert(path.clone(), field);
    }
    json!({"mappings": {
        "_meta": {"schema_version": 1},
        "dynamic_templates": [
            {"strings": {"match_mapping_type": "string", "mapping": {"type": "keyword"}}}
        ],
        "properties": properties,
    }})
}

#[cfg(test)]
mod tests;
