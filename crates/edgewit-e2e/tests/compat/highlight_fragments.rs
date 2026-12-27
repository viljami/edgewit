//! `highlight` by the `unified` and `plain` highlighters: how a value is cut into fragments, which of them are shown,
//! and what is refused.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/highlight/>

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    transcript::Transcript,
};

/// The mappings, the documents, and searches as `[highlight, query, what the hits show]`, which the unit tests of the
/// highlighter share.
const SEARCHES: &str =
    include_str!("../../../edgewit-core/src/search/highlight/tests/opensearch.json");

/// Creates `index` with the documents of [`SEARCHES`].
async fn index(name: &str, all: &Value) {
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": all["mappings"]});
    assert!(put_index(name, Some(&body)).await.status().is_success());
    for (id, document) in all["documents"].as_array().unwrap().iter().enumerate() {
        let path = format!("/{name}/_doc/{id}");
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert!(status.is_success(), "{answer}");
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;
}

/// The highlights of every document, by its id.
fn shown(answer: &Value) -> Value {
    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let marked = hits.filter_map(|hit| {
        let id = hit["_id"].as_str()?.to_owned();
        Some((id, hit.get("highlight")?.clone()))
    });
    Value::Object(marked.collect::<Map<_, _>>())
}

#[tokio::test]
async fn the_fragments_of_a_field() {
    let all: Value = serde_json::from_str(SEARCHES).unwrap();
    let name = unique_name("highlight-fragments");
    index(&name, &all).await;
    let mut wrong = Vec::new();
    for search in all["searches"].as_array().unwrap() {
        let (highlight, query) = (search[0].as_str().unwrap(), search[1].as_str().unwrap());
        let body = format!(
            r#"{{"query": {{"bool": {{"must": [{{"match_all": {{}}}}], "should": [{query}]}}}},
                "highlight": {highlight}, "_source": false, "sort": "_doc"}}"#
        );
        let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
        let found = shown(&answer);
        if found != search[2] {
            wrong.push(format!("{highlight} {query}\n{found}\n{}", search[2]));
        }
    }
    delete_index_quietly(&name).await;
    assert!(wrong.is_empty(), "{} differ: {}", wrong.len(), wrong[0]);
}

/// An index with one document for the requests of [`refusals`].
async fn one() -> Transcript {
    let mappings = json!({"properties": {
        "t": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "long"},
    }});
    let settings = json!({"number_of_shards": 1, "highlight.max_analyzed_offset": 20});
    let body = json!({"settings": settings, "mappings": mappings});
    let mut t = Transcript::create("highlight-refused", &body).await;
    let document = json!({"t": ["the quick brown fox", "a fox"], "k": "fox", "n": 1}).to_string();
    t.setup("PUT", "/{index}/_doc/1?refresh=true", &document)
        .await;
    t
}

async fn answers(highlights: &[Value]) -> Value {
    let mut t = one().await;
    for highlight in highlights {
        let query = json!({"multi_match": {"query": "fox", "fields": ["t", "k"]}});
        let body = json!({"query": query, "highlight": highlight, "_source": false}).to_string();
        t.send(
            "POST",
            "/{index}/_search?filter_path=error,status,hits.hits.highlight",
            Some(&body),
        )
        .await;
    }
    t.finish().await
}

/// What the request itself says wrong, with where it does.
#[tokio::test]
async fn options_that_do_not_parse() {
    let field = |options: Value| json!({"fields": {"t": options}});
    let highlights = [
        json!({"tags_schema": "bogus", "fields": {"t": {}}}),
        json!({"pre_tags": ["<a>"], "fields": {"t": {}}}),
        json!({"type": 1, "fields": {"t": {}}}),
        json!({"max_analyzed_offset": 5, "fields": {"t": {}}}),
        json!({"fields": 1}),
        json!({"fields": {"t": 1}}),
        json!({"fields": [1]}),
        json!({"fields": [{}]}),
        json!({"fields": [{"k": {}, "t": {}}]}),
        json!([]),
        json!({"pre_tags": [[]], "post_tags": "a", "fields": {"t": {}}}),
        json!({"fragment_size": [1], "fields": {"t": {}}}),
        field(json!({"tags_schema": "styled"})),
        field(json!({"encoder": "html"})),
        field(json!({"pre_tags": ["<a>"]})),
        field(json!({"pre_tags": 1})),
        field(json!({"no_match_size": "x"})),
        field(json!({"no_match_size": null})),
        field(json!({"type": 1})),
        field(json!({"order": 1})),
        field(json!({"fragmenter": 1})),
        field(json!({"boundary_scanner": "bogus"})),
        field(json!({"boundary_max_scan": "x"})),
        field(json!({"require_field_match": "x"})),
        field(json!({"matched_fields": 1})),
        field(json!({"highlight_query": []})),
        field(json!({"highlight_query": {}})),
        field(json!({"highlight_query": {"bogus": {}}})),
        field(json!({"highlight_query": {"match": {"t": {"query": "x", "bogus": 1}}}})),
        field(json!({"highlight_query": {"bool": {"must": {"bogus": {}}}}})),
    ];
    assert_json_snapshot!(answers(&highlights).await);
}

/// What only the shard with the field knows.
#[tokio::test]
async fn options_that_do_not_fit_the_field() {
    let field = |options: Value| json!({"fields": {"t": options}});
    let highlights = [
        field(json!({"type": "bogus"})),
        json!({"type": "bogus", "fields": {"*": {}}}),
        json!({"type": "bogus", "fields": {"gone": {}}}),
        field(json!({"type": "fvh"})),
        json!({"type": "fvh", "fields": {"*": {}}}),
        field(json!({"boundary_scanner": "chars"})),
        field(json!({"boundary_scanner": "chars", "number_of_fragments": 0})),
        json!({"fields": {"k": {"boundary_scanner": "chars"}}}),
        field(json!({"type": "plain", "boundary_scanner": "chars"})),
        field(json!({"type": "plain", "fragmenter": "bogus"})),
        field(json!({"type": "plain", "fragmenter": "bogus", "number_of_fragments": 0})),
        field(json!({"fragmenter": "bogus"})),
        field(json!({"max_analyzer_offset": 21})),
        field(json!({"type": "plain", "max_analyzer_offset": 21})),
        field(json!({"type": "plain", "max_analyzer_offset": 13})),
        field(json!({})),
        // Each value by itself is short enough.
        field(json!({"type": "plain"})),
    ];
    assert_json_snapshot!(answers(&highlights).await);
}

/// The plain highlighter counts each value by itself, and names the document.
#[tokio::test]
async fn a_long_value_is_refused_by_plain_too() {
    let mut t = one().await;
    t.setup(
        "PUT",
        "/{index}/_settings",
        r#"{"index.highlight.max_analyzed_offset": 18}"#,
    )
    .await;
    for field in ["t", "k"] {
        let highlight = json!({"type": "plain", "fields": {field: {}}});
        let body = json!({"highlight": highlight, "_source": false}).to_string();
        t.send(
            "POST",
            "/{index}/_search?filter_path=error,status,hits.hits.highlight",
            Some(&body),
        )
        .await;
    }
    assert_json_snapshot!(t.finish().await);
}
