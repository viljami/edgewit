//! Saved queries on fields that the index does not have, where `index.percolator.map_unmapped_fields_as_text` takes them
//! for `text` (ADR 0291).

use serde_json::{Map, Value};

use crate::{
    analysis::builtin,
    error::IndexError,
    fields::{self, Indexed},
    mapping::Mappings,
    search::{query::Query, term_pattern::Kind, unmapped},
};

/// What a document must match besides `query`, which may name fields that `mappings` do not have, if anything.
///
/// OpenSearch decides by the words of a saved query whether to try it. For that alone it asks for the type of the field
/// that a query on terms names before it takes the field for `text`, and holds that nothing matches it. So such a query
/// counts for the score, and in `must_not`, and never finds a document by itself.
pub fn besides(query: &Query, mappings: &Mappings) -> Option<Query> {
    if !mappings.unmapped.is_text || unmapped::first(query, mappings).is_none() {
        return None;
    }
    let mut left = query.clone();
    leave_out(&mut left, mappings).then_some(left)
}

/// Whether any was left out of `query`.
fn leave_out(query: &mut Query, mappings: &Mappings) -> bool {
    let lacks = |field: &str| fields::lookup(mappings, field).is_none();
    let finds_nothing = match query {
        Query::Term { field, .. } | Query::Terms { field, .. } => lacks(field),
        Query::Range(range) => lacks(&range.field),
        Query::InBitmap(query) => lacks(&query.field),
        Query::TermPattern(pattern) => {
            !matches!(pattern.kind, Kind::Regexp(_)) && lacks(&pattern.field)
        }
        Query::Fuzzy(fuzzy) => fuzzy.fields.iter().all(|(field, _)| lacks(field)),
        _ => false,
    };
    if finds_nothing {
        *query = Query::MatchNone;
        return true;
    }
    // All of them, without stopping at the first.
    let any = |queries: &mut dyn Iterator<Item = &mut Query>| {
        let left_out = queries.map(|query| leave_out(query, mappings));
        left_out.filter(|any| *any).count() > 0
    };
    match query {
        Query::Bool(bool) => {
            let excludes = !std::mem::take(&mut bool.must_not).is_empty();
            let clauses = [&mut bool.filter, &mut bool.must, &mut bool.should];
            any(&mut clauses.into_iter().flatten()) || excludes
        }
        Query::DisMax { queries, .. } => any(&mut queries.iter_mut()),
        Query::ConstantScore { filter, .. } => leave_out(filter, mappings),
        Query::Nested(nested) => leave_out(&mut nested.query, mappings),
        Query::ScriptScore(script) => leave_out(&mut script.query, mappings),
        Query::Boosting(query) => leave_out(&mut query.positive, mappings),
        Query::FunctionScore(query) => leave_out(&mut query.query, mappings),
        _ => false,
    }
}

/// `mappings` with the fields that `document` adds to them, if it adds any.
///
/// # Errors
///
/// Those of a dynamic template.
pub fn grown(
    mappings: &Mappings,
    document: &Map<String, Value>,
) -> Result<Option<Mappings>, IndexError> {
    if !mappings.unmapped.is_text {
        return Ok(None);
    }
    let Some(update) = mappings.dynamic_fields(document)? else {
        return Ok(None);
    };
    let mut grown = mappings.clone();
    grown.merge(&update)?;
    Ok(Some(grown))
}

/// Adds to `values` those that a query on `text` finds in the keywords of fields that `mappings` do not have.
pub fn add_words(mappings: &Mappings, values: &mut Vec<(String, Indexed)>) {
    let Some(whole) = builtin::named("keyword") else {
        return;
    };
    let words: Vec<_> = values
        .iter()
        .filter(|(path, _)| fields::lookup(mappings, path).is_none())
        .filter_map(|(path, value)| match value {
            Indexed::Keyword(text) => {
                Some((path.clone(), Indexed::Text(text.clone(), whole.clone())))
            }
            _ => None,
        })
        .collect();
    values.extend(words);
}
