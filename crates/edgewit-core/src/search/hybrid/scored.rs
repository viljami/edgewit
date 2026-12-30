//! Which queries give every document that they find a score above 0.

use crate::search::query::Query;

/// Whether `query` scores each of its documents above 0. A query that may not is searched for those that it does.
pub(super) fn always(query: &Query) -> bool {
    match query {
        Query::MatchAll { boost }
        | Query::Term { boost, .. }
        | Query::Terms { boost, .. }
        | Query::Exists { boost, .. }
        | Query::Ids { boost, .. }
        | Query::ConstantScore { boost, .. } => *boost > 0.0,
        Query::InBitmap(query) => query.boost > 0.0,
        Query::Match(query) => query.boost > 0.0,
        Query::MatchPhrase(query) => query.boost > 0.0,
        Query::Bool(query) => {
            let all = |queries: &[Query]| !queries.is_empty() && queries.iter().all(always);
            query.boost > 0.0
                && (query.must.iter().any(always)
                    || query.must.is_empty() && query.filter.is_empty() && all(&query.should))
        }
        Query::MatchNone => true,
        _ => false,
    }
}
