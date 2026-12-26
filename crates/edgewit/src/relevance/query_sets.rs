//! Query sets: what an experiment searches for. People write one, or it is a sample of what was searched.

use edgewit_core::id;
use edgewit_relevance::{queries::Entry, sample, text::TEXT};
use serde_json::{Value, json};

use super::{
    Answer, Ask, LONGEST, new_id, plain, refused,
    store::{Access, Kind, has_fields, timestamp},
};
use crate::{error::OpenSearchError, internal::Failed, render, sm_jobs::encode, ubi};

/// How many queries a sample has when nobody says it.
const SIZE: usize = 10;

/// How many queries are counted with one search.
const PAGE: usize = 1000;

fn too_many() -> axum::response::Response {
    plain(403, "Query Set Limit Exceeded.")
}

async fn keep(
    ask: &Ask,
    named: (String, String),
    sampling: &str,
    queries: &[Entry],
    pretty: bool,
) -> Answer {
    let id = new_id()?;
    let (name, description) = named;
    let queries: Vec<Value> = queries.iter().map(Entry::stored).collect();
    let set = json!({
        "id": id, "name": name, "description": description, "sampling": sampling, "timestamp": timestamp(),
        "querySetQueries": queries,
    });
    let written = ask.access()?.put(Kind::Queries, &set).await;
    written.map_err(OpenSearchError::from)?;
    let answer = json!({"query_set_id": id, "query_set_result": "CREATED"});
    Ok(render::json(&answer, pretty))
}

/// Handles `PUT /_plugins/_search_relevance/query_sets`: keeps the queries in the body.
///
/// # Errors
///
/// 400 for queries that cannot be used, and 403 for more than `plugins.search_relevance.query_set.maximum`.
#[utoipa::path(
    put,
    path = "/_plugins/_search_relevance/query_sets",
    responses(
        (status = 200, description = "The `query_set_id`."),
        (status = 400, description = "The queries cannot be used."),
        (status = 403, description = "There are too many.")
    )
)]
pub async fn create(ask: &Ask) -> Answer {
    let pretty = ask.checked()?;
    let given = ask.read()?;
    let named = given.named(LONGEST)?;
    let sampling = given.text("sampling")?.unwrap_or("manual");
    if sampling != "manual" {
        return Err(refused(
            400,
            format!("Support sampling as manual only. sampling: {sampling}"),
        ));
    }
    let queries = given.value("querySetQueries").as_array();
    let queries = queries.ok_or_else(|| plain(400, "querySetQueries must be a list"))?;
    if ask.is_too_long(queries.len()) {
        return Err(too_many());
    }
    let read = |query: &Value| match query {
        Value::Object(query) => Entry::parse(query),
        _ => Err("querySetQueries must be a list of objects".to_owned()),
    };
    let queries: Result<Vec<Entry>, String> = queries.iter().map(read).collect();
    let queries = queries.map_err(|why| plain(400, &why))?;
    keep(ask, named, sampling, &queries, pretty).await
}

/// Handles `POST /_plugins/_search_relevance/query_sets`: keeps a sample of what people searched, as User Behavior
/// Insights know it.
///
/// # Errors
///
/// 400 for a `sampling` that is none, 403 for a sample that is too large, and 409 without the index of the searches.
#[utoipa::path(
    post,
    path = "/_plugins/_search_relevance/query_sets",
    responses(
        (status = 200, description = "The `query_set_id`."),
        (status = 400, description = "The `sampling` is none of `pptss`, `random` and `topn`."),
        (status = 403, description = "The sample is too large."),
        (status = 409, description = "The index of the searches is not there.")
    )
)]
pub async fn sample(ask: &Ask) -> Answer {
    let pretty = ask.checked()?;
    let given = ask.read()?;
    let named = given.named((TEXT, TEXT))?;
    let sampling = given.text("sampling")?.unwrap_or("pptss");
    let size = given.number("querySetSize")?;
    let size = size.map_or(SIZE, |size| usize::try_from(size).unwrap_or_default());
    if ask.is_too_long(size) {
        return Err(too_many());
    }
    let index = given.text("ubiQueriesIndex")?;
    let index = index
        .filter(|index| !index.is_empty())
        .unwrap_or(ubi::QUERIES);
    if !has_fields(&ask.state.engine, index, &["user_query"]) {
        return Err(refused(409, "UBI queries index does not exist"));
    }
    if !["pptss", "random", "topn"].contains(&sampling) {
        return Err(refused(400, format!("Unknown sampler type: {sampling}")));
    }
    let counts = counts(&ask.access()?, index).await;
    let counts = counts.map_err(OpenSearchError::from)?;
    let queries = if sampling == "topn" {
        sample::top(counts, size)
    } else {
        sample::weighted(counts, size, |end| id::random(end).unwrap_or_default())
    };
    let queries: Vec<Entry> = queries.into_iter().map(Entry::of).collect();
    keep(ask, named, sampling, &queries, pretty).await
}

/// How often each query was searched, from `index`, which the user has to be allowed to search.
async fn counts(access: &Access, index: &str) -> Result<Vec<(String, u64)>, Failed> {
    let path = format!("/{}/_search", encode(index));
    let mut found = Vec::new();
    let mut after = Value::Null;
    loop {
        let mut pages = json!({
            "size": PAGE, "sources": [{"query": {"terms": {"field": "user_query"}}}]
        });
        if !after.is_null() {
            pages["after"] = after;
        }
        let body = json!({
            "size": 0,
            "query": {"bool": {"must_not": [{"term": {"user_query": ""}}]}},
            "aggs": {"queries": {"composite": pages}},
        });
        let mut answer = access.ask(axum::http::Method::POST, &path, &body).await?;
        let page = &mut answer["aggregations"]["queries"];
        after = page["after_key"].take();
        let buckets = page["buckets"].as_array().into_iter().flatten();
        found.extend(buckets.filter_map(|bucket| {
            let query = bucket["key"]["query"].as_str()?.to_owned();
            Some((query, bucket["doc_count"].as_u64()?))
        }));
        if after.is_null() {
            return Ok(found);
        }
    }
}
