//! Requests and values that OpenSearch 3.10.1 refuses, and those next to them that it takes (ADR 0250).

use std::fmt::Write;

use insta::{assert_json_snapshot, with_settings};
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Four documents in one shard.
async fn documents() -> String {
    let name = unique_name("strict-requests");
    let properties = json!({
        "t": {"type": "text"}, "u": {"type": "text"}, "k": {"type": "keyword"}, "l": {"type": "long"},
        "i": {"type": "integer"}, "b": {"type": "byte"}, "d": {"type": "double"}, "w": {"type": "wildcard"},
        "column": {"type": "keyword", "index": false}, "short": {"type": "keyword", "ignore_above": 10},
        "nowhere": {"type": "keyword", "index": false, "doc_values": false},
    });
    let index =
        json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": properties}});
    put_index(&name, Some(&index)).await;
    let mut lines = String::new();
    for (id, text) in ["a b", "a", "b c", "c"].into_iter().enumerate() {
        let document = json!({"t": text, "u": text, "k": text, "l": id, "i": id, "b": id, "d": id});
        writeln!(lines, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}").unwrap();
    }
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    name
}

/// The status of an answer, and the ids that it holds, its result or its error.
fn shown(status: u16, answer: &Value) -> String {
    let said = if let Some(error) = answer.get("error") {
        let root = &error["root_cause"][0];
        let reason = root["reason"].as_str().unwrap_or_default();
        // Where a name is given twice, OpenSearch says in bytes from the start, and Edgewit as line and column.
        let place = if reason.starts_with("Duplicate") {
            " at ["
        } else {
            "\0"
        };
        let reason = reason.split(place).next().unwrap_or_default().trim_end();
        format!("{}: {reason}", root["type"])
    } else if let Some(hits) = answer["hits"]["hits"].as_array() {
        let ids = hits.iter().filter_map(|hit| hit["_id"].as_str());
        ids.collect::<Vec<_>>().join(" ")
    } else if let Some(count) = answer.get("count") {
        count.to_string()
    } else {
        answer["result"].to_string()
    };
    format!("{status} {}", said.replace('"', "'"))
}

/// What OpenSearch answers to each `body` sent to `path` of the index.
async fn answers(
    method: &str,
    path: &str,
    bodies: impl IntoIterator<Item = impl AsRef<str>>,
) -> Map<String, Value> {
    let name = documents().await;
    let mut all = Map::new();
    for body in bodies {
        let body = body.as_ref();
        let (status, answer) = call(method, &format!("/{name}/{path}"), Some(body)).await;
        let key: String = body.replace('"', "'").chars().take(120).collect();
        all.insert(key, shown(status.as_u16(), &answer).into());
    }
    delete_index_quietly(&name).await;
    all
}

/// The body of a search for each of `queries`.
fn searches<'a>(queries: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let body = |query| format!(r#"{{"query": {query}}}"#);
    queries.into_iter().map(body).collect()
}

/// Queries whose `minimum_should_match` is no number, as search, count and `_validate/query` answer them.
#[tokio::test]
async fn a_minimum_that_is_no_number() {
    let bodies = searches([
        r#"{"match": {"t": {"query": "a b", "minimum_should_match": "x"}}}"#,
        r#"{"match": {"t": {"query": "a", "minimum_should_match": "x"}}}"#,
        r#"{"match": {"t": {"query": "a b", "operator": "and", "minimum_should_match": "x"}}}"#,
        r#"{"match": {"t": {"query": "a b", "minimum_should_match": "1.5"}}}"#,
        r#"{"match": {"t": {"query": "a b", "minimum_should_match": ""}}}"#,
        r#"{"match": {"t": {"query": "a b", "minimum_should_match": "1<"}}}"#,
        r#"{"match": {"t": {"query": "a b", "minimum_should_match": "2<x"}}}"#,
        r#"{"match": {"k": {"query": "a", "minimum_should_match": "x"}}}"#,
        r#"{"match_bool_prefix": {"t": {"query": "a b", "minimum_should_match": "x"}}}"#,
        r#"{"multi_match": {"query": "a b", "fields": ["t", "u"], "minimum_should_match": "x"}}"#,
        r#"{"multi_match": {"query": "a b", "fields": ["t", "u"], "type": "cross_fields", "minimum_should_match": "x"}}"#,
        r#"{"query_string": {"query": "a b", "fields": ["t"], "minimum_should_match": "x"}}"#,
        r#"{"simple_query_string": {"query": "a b", "fields": ["t"], "minimum_should_match": "x"}}"#,
        r#"{"bool": {"should": [{"term": {"k": "a"}}, {"term": {"k": "c"}}], "minimum_should_match": "x"}}"#,
        r#"{"bool": {"should": [{"term": {"k": "a"}}], "minimum_should_match": "x"}}"#,
        r#"{"bool": {"must": [{"term": {"k": "a"}}], "minimum_should_match": "x"}}"#,
        r#"{"bool": {"filter": {"bool": {"should": [{"term": {"k": "a"}}, {"term": {"k": "c"}}], "minimum_should_match": "x"}}}}"#,
    ]);
    let found = answers("POST", "_search", &bodies).await;
    let counted = answers("POST", "_count", &bodies).await;
    with_settings!({description => "Compat: a minimum_should_match that is no number"}, {
        assert_json_snapshot!(json!({"found": found, "counted": counted}));
    });
}

/// Bodies of a search that name something twice, or ask for what does not go together.
#[tokio::test]
async fn searches_that_contradict_themselves() {
    let bodies = [
        r#"{"size": 1, "size": 2}"#,
        r#"{"query": {"match_all": {}}, "query": {"term": {"k": "c"}}}"#,
        r#"{"query": {"term": {"k": "a", "k": "c"}}}"#,
        r#"{"query": {"bool": {"must": [], "must": []}}}"#,
        r#"{"size": 0, "aggs": {"a": {"max": {"field": "l"}}, "a": {"min": {"field": "l"}}}}"#,
        r#"{"from": 1, "search_after": [1], "sort": ["l"]}"#,
        r#"{"from": 0, "search_after": [1], "sort": ["l"]}"#,
        r#"{"collapse": {"field": "k", "inner_hits": {"size": 1}}}"#,
        r#"{"query": {"exists": {"field": ""}}}"#,
        r#"{"query": {"term": {"k": {"value": "a", "boost": "NaN"}}}}"#,
        r#"{"query": {"term": {"k": {"value": "a", "boost": "Infinity"}}}}"#,
        r#"{"query": {"term": {"k": {"value": "a", "boost": 1e40}}}}"#,
    ];
    let found = answers("POST", "_search", bodies).await;
    // A parameter of the URL counts more than the body.
    let first = answers("POST", "_search?from=0&size=1", bodies).await;
    with_settings!({description => "Compat: searches that contradict themselves"}, {
        assert_json_snapshot!(json!({"found": found, "from_the_first": first}));
    });
}

/// `escape` of `query_string`, which takes the syntax for text.
#[tokio::test]
async fn an_escaped_query_string() {
    let bodies = searches([
        r#"{"query_string": {"query": "a*", "fields": ["t"]}}"#,
        r#"{"query_string": {"query": "a*", "fields": ["t"], "escape": true}}"#,
        r#"{"query_string": {"query": "x*", "fields": ["t"], "escape": true}}"#,
        r#"{"query_string": {"query": "t:a", "fields": ["t"], "escape": true}}"#,
        r#"{"query_string": {"query": "k:a", "fields": ["u"], "escape": true}}"#,
        r#"{"query_string": {"query": "(b", "fields": ["t"], "escape": true}}"#,
        r#"{"query_string": {"query": "a AND b", "fields": ["t"], "escape": true}}"#,
        r#"{"query_string": {"query": "-a", "fields": ["t"], "escape": true}}"#,
    ]);
    let found = answers("POST", "_search", &bodies).await;
    with_settings!({description => "Compat: query_string with escape"}, {
        assert_json_snapshot!(found);
    });
}

/// Numbers next to the limits of their fields.
#[tokio::test]
async fn numbers_out_of_range() {
    let bodies = searches([
        r#"{"term": {"i": 2147483647}}"#,
        r#"{"term": {"i": 2147483648}}"#,
        r#"{"term": {"i": "3000000000"}}"#,
        r#"{"term": {"i": 1e10}}"#,
        r#"{"terms": {"i": [1, 3000000000]}}"#,
        r#"{"range": {"i": {"lte": 3000000000}}}"#,
        r#"{"range": {"i": {"gte": -3000000000}}}"#,
        r#"{"match": {"i": 3000000000}}"#,
        r#"{"term": {"b": 300}}"#,
        r#"{"term": {"b": 3000000000}}"#,
        r#"{"term": {"l": 9223372036854775807}}"#,
        r#"{"term": {"l": 9223372036854775808}}"#,
        r#"{"term": {"l": "9223372036854775808"}}"#,
        r#"{"range": {"l": {"lte": 1e19}}}"#,
        r#"{"term": {"l": "1d"}}"#,
        r#"{"term": {"l": " 1"}}"#,
        r#"{"term": {"i": "1d"}}"#,
        r#"{"term": {"i": " 1"}}"#,
        r#"{"term": {"l": "1e0"}}"#,
        r#"{"range": {"d": {"lte": 1e300}}}"#,
    ]);
    let found = answers("POST", "_search", &bodies).await;
    with_settings!({description => "Compat: numbers out of range"}, {
        assert_json_snapshot!(found);
    });
}

/// Documents that name something twice or hold a value that their field cannot.
#[tokio::test]
async fn documents_that_are_refused() {
    let long = |field: &str, length| format!(r#"{{"{field}": "{}"}}"#, "x".repeat(length));
    let mut bodies = [
        r#"{"i": 1, "i": 2}"#,
        r#"{"new": [{"a": 1, "a": 1}]}"#,
        r#"{"new": [{"a": 1}, {"a": 1}]}"#,
        r#"{"l": "1d"}"#,
        r#"{"l": " 1"}"#,
        r#"{"l": "1e2"}"#,
        r#"{"i": "1d"}"#,
        r#"{"d": " 1 "}"#,
    ]
    .map(str::to_owned)
    .to_vec();
    bodies.push(long("k", 32_766));
    bodies.push(long("column", 32_766));
    let written = answers("PUT", "_doc/9", &bodies).await;
    let mut too_long = Map::new();
    for field in ["k", "column", "w", "nowhere", "short"] {
        let answer = answers("PUT", "_doc/9", [long(field, 32_767)]).await;
        too_long.extend(answer);
    }
    with_settings!({description => "Compat: documents that are refused"}, {
        assert_json_snapshot!(json!({"written": written, "too_long": too_long}));
    });
}
