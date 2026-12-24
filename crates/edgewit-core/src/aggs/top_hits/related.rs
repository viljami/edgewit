//! The matches of a search as a query, for the search of the documents that a `children` or `parent` leads to from them.

use crate::search::{
    Filters, Target,
    function_score::{BoostMode, FunctionScore, ScoreMode},
    query::{Bool, Query},
    request::SearchRequest,
};

/// What the user's role shows of each index: an alias that the search named does not filter the relatives.
pub(super) fn roles(targets: &[Target]) -> Filters {
    let shown = targets
        .iter()
        .filter_map(|(meta, _)| Some((meta.name.clone(), meta.role()?.clone())));
    shown.collect()
}

/// What `query`, that of `base` for a bucket, finds with the alias filters and the `min_score` of `base`.
pub(super) fn matches(base: &SearchRequest, query: Query) -> Query {
    let query = match base.narrow.min_score {
        None => query,
        least => Query::FunctionScore(Box::new(FunctionScore {
            query,
            functions: Vec::new(),
            score_mode: ScoreMode::Multiply,
            boost_mode: BoostMode::Multiply,
            max_boost: f32::MAX,
            min_score: least,
            boost: 1.0,
        })),
    };
    if base.filters.is_empty() {
        return query;
    }
    let of_index = |(index, filter): (&String, &Query)| {
        let own = Query::Term {
            field: "_index".to_owned(),
            value: index.as_str().into(),
            boost: 1.0,
        };
        let others = Query::Bool(Bool {
            must_not: vec![own],
            boost: 1.0,
            ..Bool::default()
        });
        Query::Bool(Bool {
            should: vec![filter.clone(), others],
            boost: 1.0,
            ..Bool::default()
        })
    };
    Query::Bool(Bool {
        must: vec![query],
        filter: base.filters.iter().map(of_index).collect(),
        boost: 1.0,
        ..Bool::default()
    })
}
