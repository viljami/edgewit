//! What reads the hidden fields of a `search_as_you_type` field (ADR 0234): a phrase looks for runs of its words, and the start
//! of a text is a term of the index.

use serde_json::Value;

use super::{
    places::{Place, Places},
    query::Query,
    rewrite::Method,
    term_pattern::{Kind, TermPattern},
};
use crate::mapping::{
    Mappings,
    typing::{Parts, Typed},
};

/// `query`, or when it is on a `search_as_you_type` field and has several words side by side, the same phrase of runs of
/// them, as long as the field has.
#[must_use]
pub fn phrase(mappings: &Mappings, query: Places) -> Places {
    let positions = query.places.iter().map(|place| place.position);
    if query.slop > 0 || query.places.len() < 2 || !positions.eq((0..).take(query.places.len())) {
        return query;
    }
    let has_runs = mappings.is_indexed(&query.field) && mappings.has_positions(&query.field);
    let Some(parts) = mappings
        .typed_parts(&query.field)
        .filter(|parts| has_runs && !parts.on.is_hidden())
    else {
        return query;
    };
    let (field, size) = parts.runs(query.places.len());
    Places {
        field,
        places: joined(&query.places, size),
        ..query
    }
}

/// Each `size` neighbours of `places` as one place, with a text for each choice of their words.
#[must_use]
pub fn joined(places: &[Place], size: usize) -> Vec<Place> {
    let runs = places.windows(size).map(|run| {
        let words = run.iter().fold(vec![String::new()], |before, place| {
            let before = before.iter();
            before
                .flat_map(|text| {
                    let space = if text.is_empty() { "" } else { " " };
                    let words = place.words.iter();
                    words.map(move |word| format!("{text}{space}{word}"))
                })
                .collect()
        });
        Place {
            words,
            position: run[0].position,
        }
    });
    runs.collect()
}

/// The query that `query`, a `prefix`, is in the index of a `search_as_you_type` field, with a score that says how rare the
/// start is; `None` for another field, and for a text that is too long.
#[must_use]
pub fn weighed(mappings: &Mappings, query: &TermPattern) -> Option<Query> {
    if query.kind != Kind::Prefix {
        return None;
    }
    // OpenSearch finds nothing in runs that are not indexed, and refuses the other parts by their own name.
    let is_empty =
        |parts: &Parts| matches!(parts.on, Typed::Runs(_)) && !mappings.is_indexed(parts.whole());
    let parts = mappings.typed_parts(&query.field);
    let parts = parts.filter(|parts| !is_empty(parts))?;
    let field = parts.starts();
    let kind = match query.value.is_empty() {
        // Every run has a start, and so does every start.
        true if field == query.field => return None,
        true => Kind::Prefix,
        false => Kind::Term,
    };
    if !parts.has_start(&query.value) {
        return None;
    }
    Some(if query.case_insensitive || kind == Kind::Prefix {
        Query::TermPattern(TermPattern {
            kind,
            field,
            ..query.clone()
        })
    } else {
        Query::Term {
            field,
            value: Value::String(query.value.clone()),
            boost: query.boost,
        }
    })
}

/// The `prefix` that `query`, a `wildcard`, is when only its end is open; it is itself when it is no such pattern.
#[must_use]
pub fn open_ended(query: TermPattern) -> TermPattern {
    let start = match query.kind {
        Kind::Wildcard => query.value.strip_suffix('*').and_then(literal),
        _ => None,
    };
    match start {
        Some(value) => TermPattern {
            kind: Kind::Prefix,
            value,
            ..query
        },
        None => query,
    }
}

/// The text that `pattern` stands for, without its escapes; `None` when it has a wildcard, or ends in the middle of an escape.
fn literal(pattern: &str) -> Option<String> {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '*' | '?' => return None,
            '\\' => chars.next()?,
            c => c,
        });
    }
    Some(out)
}

/// As [`weighed`], with the constant score of a `prefix` unless its `rewrite` scores its terms; on the field of the starts
/// itself OpenSearch weighs them.
#[must_use]
pub fn starting(mappings: &Mappings, query: &TermPattern) -> Option<Query> {
    let found = weighed(mappings, query)?;
    let is_plain = |method| matches!(method, Method::Constant | Method::ConstantBoolean);
    if query.rewrite.is_some_and(|method| !is_plain(method)) {
        return Some(found);
    }
    Some(match found {
        Query::Term {
            field,
            value,
            boost,
        } if field != query.field => Query::ConstantScore {
            filter: Box::new(Query::Term {
                field,
                value,
                boost: 1.0,
            }),
            boost,
        },
        found => found,
    })
}

#[cfg(test)]
mod tests;
