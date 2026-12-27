//! `_name`: a query that has one is listed in the `matched_queries` of the hits it matches. [`note`] finds it as the query
//! is parsed, wherever it is in the request.
//! <https://docs.opensearch.org/3.10/query-dsl/#named-queries>

use std::cell::RefCell;

use super::query::Query;
use crate::json_tree::{Field, Kind};

/// A query and its `_name`.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: String,
    pub query: Query,
}

/// The named queries of a request.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NamedQueries {
    pub queries: Vec<Named>,
    /// `include_named_queries_score`: whether to show the scores they give.
    pub scored: bool,
}

impl NamedQueries {
    /// What `parse` answers, whose named queries join these. The last query of a name counts.
    pub fn parsing<T>(&mut self, parse: impl FnOnce() -> T) -> T {
        let (parsed, found) = collecting(parse);
        self.add(found);
        parsed
    }

    pub fn add(&mut self, more: Vec<Named>) {
        for named in more {
            let mut known = self.queries.iter_mut();
            match known.find(|other| other.name == named.name) {
                Some(other) => *other = named,
                None => self.queries.push(named),
            }
        }
    }
}

/// The queries that have their `_name` with the options of their field.
const BY_FIELD: &[&str] = &[
    "term",
    "range",
    "match",
    "match_phrase",
    "match_phrase_prefix",
    "match_bool_prefix",
    "prefix",
    "wildcard",
    "regexp",
    "fuzzy",
    "terms_set",
    "neural_sparse",
];

thread_local! {
    /// The named queries of what [`collecting`] parses.
    static FOUND: RefCell<Option<Vec<Named>>> = const { RefCell::new(None) };
}

/// What `parse` answers, with the named queries it parsed. Those are not found by a `collecting` around this one.
pub fn collecting<T>(parse: impl FnOnce() -> T) -> (T, Vec<Named>) {
    let outer = FOUND.replace(Some(Vec::new()));
    let parsed = parse();
    let found = FOUND.replace(outer).unwrap_or_default();
    (parsed, found)
}

/// Gives `found`, queries that `collecting` found, to the one around it too.
pub fn share(found: &[Named]) {
    FOUND.with_borrow_mut(|around| {
        if let Some(around) = around {
            around.extend_from_slice(found);
        }
    });
}

/// Keeps `query`, parsed from `clause`, when it has a name.
pub fn note(clause: &Field, query: &Query) {
    FOUND.with_borrow_mut(|found| {
        if let (Some(found), Some(name)) = (found, name(clause)) {
            let query = query.clone();
            found.push(Named { name, query });
        }
    });
}

fn name(clause: &Field) -> Option<String> {
    let fields = clause.value.fields()?;
    let mut options = fields.iter();
    if BY_FIELD.contains(&clause.name.as_str()) {
        options = fields.first()?.value.fields()?.iter();
    }
    let given = options.rfind(|option| option.name == "_name")?;
    match &given.value.kind {
        Kind::String(name) => Some(name.clone()),
        Kind::Number(_) | Kind::Bool(_) => Some(given.value.to_value().to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
