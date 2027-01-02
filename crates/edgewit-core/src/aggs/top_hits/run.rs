//! The searches for the hits of one bucket.

use serde_json::{Value, json};

use super::{
    objects::{NAME, Pages, of_objects},
    scope::{Level, Scope},
};
use crate::{
    error::IndexError,
    fields,
    mapping::FieldType,
    search::{
        self, SearchResult, Target,
        annotate::Explain,
        nested::{inner_hits::InnerHits, is_under},
        query::{Bool, Query},
        request::{Among, HitMeta, SearchRequest, SortSpec, is_default},
        source::SourceFilter,
    },
};

/// The best documents of a bucket.
pub(super) fn documents(
    targets: &[Target],
    base: &SearchRequest,
    scope: &Scope<Query>,
    request: &SearchRequest,
) -> Result<Value, IndexError> {
    let is_default = is_default(&request.sort);
    let request = SearchRequest {
        rescore: if is_default {
            base.rescore.clone()
        } else {
            Vec::new()
        },
        named: base.named.clone(),
        ..of_bucket(base, scoped(base, scope), request)
    };
    let mut result = search::search(targets, &request)?;
    if !is_default && !request.track_scores {
        for hit in &mut result.hits {
            hit["_score"] = Value::Null;
        }
        result.max_score = None;
    }
    let (total, _) = result.total.unwrap_or_default();
    Ok(json!({"hits": {
        "total": {"value": total, "relation": "eq"},
        "max_score": result.max_score.unwrap_or(Value::Null),
        "hits": result.hits,
    }}))
}

/// The best objects of a bucket of `total` objects.
pub(super) fn objects(
    targets: &[Target],
    base: &SearchRequest,
    scope: &Scope<Query>,
    request: &SearchRequest,
    total: &Value,
) -> Result<Value, IndexError> {
    let mut pages = Pages::new(request, |field| {
        let mut types = targets
            .iter()
            .map(|(meta, _)| fields::lookup(&meta.mappings, field));
        types.any(|kind| matches!(kind, Some(FieldType::Ip)))
    });
    if total.as_u64() == Some(0) {
        return Ok(pages.shown(total));
    }
    let query = of(base, scope.showing(shown(base, scope, request), outer));
    let sort = by_objects(&request.sort, scope.levels());
    loop {
        let asked = SearchRequest {
            from: 0,
            size: pages.size,
            sort: sort.clone(),
            track_scores: true,
            source: SourceFilter {
                enabled: false,
                ..SourceFilter::default()
            },
            fields: Vec::new(),
            docvalue_fields: Vec::new(),
            script_fields: Vec::new(),
            stored_fields: Vec::new(),
            // An object of a bucket has its `_id`, whatever `request` says.
            hit_meta: HitMeta {
                no_stored_fields: false,
                ..request.hit_meta
            },
            highlight: None,
            ..of_bucket(base, query.clone(), request)
        };
        let SearchResult {
            hits, max_score, ..
        } = search::search(targets, &asked)?;
        if !pages.take(hits, max_score.unwrap_or_default()) {
            return Ok(pages.shown(total));
        }
    }
}

/// `request` as a search for what `query` finds, with what `base` says of its documents.
fn of_bucket(base: &SearchRequest, query: Query, request: &SearchRequest) -> SearchRequest {
    SearchRequest {
        query,
        filters: base.filters.clone(),
        narrow: base.narrow.of_bucket(),
        track_total_hits: Some(u64::MAX),
        aggs: None,
        explain: request.explain.part_of(base),
        ..request.clone()
    }
}

/// What to show of the objects of a document.
fn shown(base: &SearchRequest, scope: &Scope<Query>, request: &SearchRequest) -> InnerHits {
    let mut request = SearchRequest {
        from: 0,
        size: request.from.saturating_add(request.size),
        sort: of_objects(&request.sort),
        // An object shows these of its document.
        explain: Explain::No,
        hit_meta: HitMeta {
            version: false,
            seq_no_primary_term: false,
            ..request.hit_meta
        },
        ..request.clone()
    };
    if let (Some(highlight), Some(level)) = (&mut request.highlight, scope.levels().last()) {
        let mut looked_for = Vec::new();
        about(&base.query, &level.path, &mut looked_for);
        let looked_for = Query::Bool(Bool {
            should: looked_for,
            boost: 1.0,
            ..Bool::default()
        });
        for field in &mut highlight.fields {
            field
                .query
                .get_or_insert_with(|| Box::new(looked_for.clone()));
        }
    }
    InnerHits::of_bucket(NAME, request)
}

/// Every object, for those that are in it.
fn outer() -> InnerHits {
    let request = SearchRequest {
        size: u64::MAX,
        source: SourceFilter {
            enabled: false,
            ..SourceFilter::default()
        },
        ..SearchRequest::default()
    };
    InnerHits::of_bucket(NAME, request)
}

/// Adds what `query` looks for in the objects at `path`.
fn about(query: &Query, path: &str, found: &mut Vec<Query>) {
    match query {
        Query::Bool(bool) => {
            for query in [&bool.filter, &bool.must, &bool.should]
                .into_iter()
                .flatten()
            {
                about(query, path, found);
            }
        }
        Query::ConstantScore { filter, .. } => about(filter, path, found),
        Query::DisMax { queries, .. } => {
            for query in queries {
                about(query, path, found);
            }
        }
        Query::FunctionScore(query) => about(&query.query, path, found),
        Query::Nested(nested) if nested.path == path => found.push((*nested.query).clone()),
        Query::Nested(nested) => about(&nested.query, path, found),
        _ => {}
    }
}

/// `sort` for documents: each by the first of its objects at the last of `levels`, and documents with equal ones in
/// the order they were written in.
fn by_objects(sort: &[SortSpec], levels: &[Level<Query>]) -> Vec<SortSpec> {
    if is_default(sort) {
        return Vec::new();
    }
    let path = levels.last().map_or("", |level| &level.path);
    let own = sort.iter().map(|spec| {
        let inside = spec.among.clone().map(|among| {
            let inside = among.path.as_deref();
            if inside.is_some_and(|inside| is_under(inside, path)) {
                among
            } else {
                // The objects are none of their own, so none has a value.
                Among {
                    path: Some(path.to_owned()),
                    filter: Some(Query::MatchNone),
                    ..Among::default()
                }
            }
        });
        let among = levels.iter().rev().fold(inside, |nested, level| {
            Some(Among {
                path: Some(level.path.clone()),
                filter: Some(level.query()),
                max_children: None,
                nested: nested.map(Box::new),
            })
        });
        let is_own = ["_score", "_doc", "_index"].contains(&spec.field.as_str());
        SortSpec {
            among: among.filter(|_| !is_own),
            ..spec.clone()
        }
    });
    own.chain([SortSpec::new("_doc", false)]).collect()
}

/// What `base` looks for, limited to the documents of `scope`.
pub(super) fn scoped(base: &SearchRequest, scope: &Scope<Query>) -> Query {
    of(base, scope.conditions())
}

/// `base`'s query, limited to the documents that match every one of `filter`.
fn of(base: &SearchRequest, filter: Vec<Query>) -> Query {
    if filter.is_empty() {
        base.query.clone()
    } else {
        Query::Bool(Bool {
            must: vec![base.query.clone()],
            filter,
            boost: 1.0,
            ..Bool::default()
        })
    }
}

#[cfg(test)]
mod tests;
