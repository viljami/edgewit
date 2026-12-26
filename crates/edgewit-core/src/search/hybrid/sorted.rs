//! What a search with a `hybrid` may sort by: its score, best first, or fields.

use crate::{error::IndexError, search::request::SearchRequest};

const SCORE: &str = "_score";

/// Whether `request` ranks its hits by their score alone.
#[must_use]
pub(super) fn by_score(request: &SearchRequest) -> bool {
    match request.sort.as_slice() {
        [] => true,
        [first, ..] => first.field == SCORE,
    }
}

/// Checks the `sort` of `request` and what may not go with it.
pub(super) fn check(request: &SearchRequest) -> Result<(), IndexError> {
    let sort = request.sort.as_slice();
    let refused = |why| Err(IndexError::illegal_argument(why));
    let by_score_alone = sort.iter().all(|spec| spec.field == SCORE);
    if request.search_after.is_some() && by_score_alone {
        return refused("Sort must contain at least one field.");
    }
    if sort.is_empty() || matches!(sort, [only] if only.field == SCORE && only.descending) {
        return Ok(());
    }
    let scores = sort.iter().filter(|spec| spec.field == SCORE).count();
    let (by_scores, fields) = (scores > 0, scores < sort.len());
    if by_scores && fields {
        if request.collapse.is_none() {
            return refused(
                "_score sort criteria cannot be applied with any other criteria unless the query uses collapse with \
                 _score as the primary, descending key. Please select one sort criteria out of them.",
            );
        }
        if sort[0].field != SCORE {
            return refused(
                "_score must be the primary sort key when combined with a field in a hybrid query with collapse",
            );
        }
        if !sort[0].descending {
            return refused(
                "_score must be sorted descending when combined with a field in a hybrid query with collapse",
            );
        }
    }
    if scores > 1 {
        return refused(
            "Sorting a hybrid query by _score more than once is not supported; use a single \"_score\" sort criterion.",
        );
    }
    if by_scores && !fields && request.collapse.is_none() {
        return refused(
            "Sorting a hybrid query by _score in ascending order is not supported; hybrid results are ranked by \
             descending relevance. Use \"order\": \"desc\" for _score, or sort by a field.",
        );
    }
    if request.track_scores {
        return refused(if fields {
            "Hybrid search results when sorted by any field, docId or _id, track_scores must be set to false."
        } else {
            "Hybrid search results are by default sorted by _score, track_scores must be set to false."
        });
    }
    if request.narrow.min_score.is_some() && fields {
        return refused(
            "Hybrid search results when sorted by any field, docId or _id, min_score cannot be set.",
        );
    }
    Ok(())
}
