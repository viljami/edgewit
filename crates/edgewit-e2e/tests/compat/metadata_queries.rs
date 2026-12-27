//! Queries, sorts, aggregations and `docvalue_fields` on the metadata fields `_id`, `_index` and `_seq_no` (ADR 0229).
//! <https://docs.opensearch.org/3.10/mappings/metadata-fields/index/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

/// Four documents: `n` is 1 to 4 as the id is, but `Ab` for the last, and `c` holds an object.
async fn documents(name: &str) -> Transcript {
    let mut t = Transcript::create(
        name,
        &json!({
            "settings": {"number_of_replicas": 0},
            "mappings": {"properties": {
                "n": {"type": "long"},
                "c": {"type": "nested", "properties": {"k": {"type": "keyword"}}},
            }},
            "aliases": {},
        }),
    )
    .await;
    t.send(
        "POST",
        "/_aliases?filter_path=acknowledged",
        Some(r#"{"actions":[{"add":{"index":"{index}","alias":"{index}-alias"}}]}"#),
    )
    .await;
    for (id, n) in [("1", 1), ("2", 2), ("3", 3), ("Ab", 4)] {
        let document = json!({"n": n, "c": [{"k": "x"}]}).to_string();
        let path = format!("/{{index}}/_doc/{id}?refresh=true&filter_path=result,_seq_no");
        t.send("PUT", &path, Some(&document)).await;
    }
    t
}

/// Sends each of `bodies` to `path`.
async fn all(t: &mut Transcript, path: &str, bodies: &[Value]) {
    for body in bodies {
        t.send("POST", path, Some(&body.to_string())).await;
    }
}

/// The hits of each query, or why it is refused.
async fn found(name: &str, queries: &[Value]) -> Value {
    let mut t = documents(name).await;
    let bodies: Vec<Value> = queries
        .iter()
        .map(|query| json!({"query": query, "sort": ["_score", "n"]}))
        .collect();
    let path = "/{index}/_search?filter_path=hits.total.value,hits.hits._id,hits.hits._score,hits.hits.matched_queries,error.root_cause.type,error.root_cause.reason";
    all(&mut t, path, &bodies).await;
    t.finish().await
}

#[tokio::test]
async fn ids() {
    let queries = [
        json!({"term": {"_id": "1"}}),
        json!({"term": {"_id": {"value": "Ab", "boost": 2}}}),
        json!({"term": {"_id": "ab"}}),
        json!({"term": {"_id": ""}}),
        json!({"terms": {"_id": [1, "3", "9"], "boost": 3}}),
        json!({"match": {"_id": {"query": "2", "_name": "by id"}}}),
        json!({"match": {"_id": "1 2"}}),
        json!({"match_phrase": {"_id": "2"}}),
        json!({"multi_match": {"query": "2", "fields": ["_id", "n"]}}),
        json!({"query_string": {"query": "_id:(1 OR Ab)"}}),
        json!({"bool": {"must_not": [{"term": {"_id": "1"}}]}}),
        json!({"bool": {"filter": [{"terms": {"_id": ["1", "2"]}}], "should": [{"term": {"_id": "2"}}]}}),
        json!({"nested": {"path": "c", "query": {"term": {"_id": "2"}}}}),
        json!({"prefix": {"_id": "1"}}),
        json!({"wildcard": {"_id": "*"}}),
        json!({"regexp": {"_id": ".*"}}),
        json!({"fuzzy": {"_id": "1"}}),
        json!({"range": {"_id": {"gte": "1"}}}),
        json!({"match_phrase_prefix": {"_id": "1"}}),
        json!({"ids": {"values": "1"}}),
        json!({"ids": {"values": ["1", 2]}}),
    ];
    assert_json_snapshot!(found("metadata-ids", &queries).await);
}

#[tokio::test]
async fn indices() {
    let queries = [
        json!({"term": {"_index": "{index}"}}),
        json!({"term": {"_index": {"value": "{index}-alias", "boost": 2}}}),
        json!({"term": {"_index": "metadata-*"}}),
        json!({"term": {"_index": "other"}}),
        json!({"terms": {"_index": ["other", "{index}"]}}),
        json!({"match": {"_index": "{index}"}}),
        json!({"prefix": {"_index": "metadata"}}),
        json!({"prefix": {"_index": "etadata"}}),
        json!({"wildcard": {"_index": {"value": "META*", "case_insensitive": true}}}),
        json!({"query_string": {"query": "_index:metadata* AND n:2"}}),
        json!({"bool": {"must_not": [{"term": {"_index": "{index}"}}]}}),
        json!({"bool": {"must_not": [{"term": {"_index": "other"}}], "filter": [{"term": {"n": 1}}]}}),
        json!({"nested": {"path": "c", "query": {"term": {"_index": "{index}"}}}}),
        json!({"function_score": {"functions": [{"filter": {"term": {"_index": "{index}"}}, "weight": 5}]}}),
        json!({"regexp": {"_index": ".*"}}),
        json!({"range": {"_index": {"gte": "a"}}}),
        json!({"fuzzy": {"_index": "a"}}),
    ];
    assert_json_snapshot!(found("metadata-indices", &queries).await);
}

#[tokio::test]
async fn sequence_numbers() {
    let queries = [
        json!({"term": {"_seq_no": 1}}),
        json!({"term": {"_seq_no": {"value": "1", "boost": 2}}}),
        json!({"terms": {"_seq_no": [0, 2.0]}}),
        json!({"match": {"_seq_no": "3"}}),
        json!({"range": {"_seq_no": {"gt": 0, "lte": "2"}}}),
        json!({"range": {"_seq_no": {"gte": 1, "lt": 2.0}}}),
        json!({"query_string": {"query": "_seq_no:[1 TO 2]"}}),
        json!({"nested": {"path": "c", "query": {"term": {"_seq_no": 3}}}}),
        json!({"function_score": {"field_value_factor": {"field": "_seq_no"}, "boost_mode": "replace"}}),
        json!({"term": {"_seq_no": 1.5}}),
        json!({"term": {"_seq_no": "x"}}),
        json!({"wildcard": {"_seq_no": "*"}}),
        json!({"term": {"_seq_no": {"value": "1", "case_insensitive": true}}}),
        json!({"term": {"_version": 1}}),
        json!({"match": {"_source": "x"}}),
        json!({"exists": {"field": "_source"}}),
    ];
    assert_json_snapshot!(found("metadata-seq-nos", &queries).await);
}

#[tokio::test]
async fn aggregations() {
    let mut t = documents("metadata-aggs").await;
    let aggs = [
        json!({"terms": {"field": "_index"}}),
        json!({"terms": {"field": "_index", "include": "other"}}),
        json!({"terms": {"field": "_id", "order": {"_key": "desc"}, "size": 2}}),
        json!({"terms": {"field": "_seq_no"}}),
        json!({"cardinality": {"field": "_index"}}),
        json!({"value_count": {"field": "_id"}}),
        json!({"missing": {"field": "_index"}}),
        json!({"stats": {"field": "_seq_no"}}),
        json!({"histogram": {"field": "_seq_no", "interval": 2}}),
        json!({"filter": {"terms": {"_id": ["1", "2"]}}, "aggs": {"i": {"terms": {"field": "_index"}}}}),
        json!({"composite": {"size": 2, "sources": [{"i": {"terms": {"field": "_index"}}}, {"d": {"terms": {"field": "_id"}}}]}}),
        json!({"multi_terms": {"terms": [{"field": "_index"}, {"field": "n"}]}}),
        json!({"nested": {"path": "c"}, "aggs": {"i": {"terms": {"field": "_index"}}, "s": {"max": {"field": "_seq_no"}}}}),
        json!({"avg": {"field": "_id"}}),
        json!({"terms": {"field": "_version"}}),
        json!({"terms": {"field": "_source"}}),
    ];
    let bodies: Vec<Value> = aggs
        .iter()
        .map(|agg| json!({"size": 0, "query": {"range": {"n": {"lte": 3}}}, "aggs": {"a": agg}}))
        .collect();
    let path = "/{index}/_search?typed_keys&filter_path=aggregations,error.root_cause.type,error.root_cause.reason";
    all(&mut t, path, &bodies).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn sorts_and_values() {
    let mut t = documents("metadata-values-of").await;
    let bodies = [
        json!({"sort": ["_id"]}),
        json!({"sort": [{"_id": "desc"}], "search_after": ["3"]}),
        json!({"sort": [{"_seq_no": {"order": "desc"}}]}),
        json!({"sort": [{"_index": "desc"}, "n"], "size": 1}),
        json!({"sort": ["_version"]}),
        json!({"docvalue_fields": ["_id", "_index", "_seq_no", "n"], "size": 1}),
        json!({"docvalue_fields": ["_i[d", "_se*"], "size": 1}),
        json!({"docvalue_fields": [{"field": "_seq_no", "format": "000"}], "size": 1}),
        json!({"docvalue_fields": ["_version"], "size": 1}),
        json!({"collapse": {"field": "_id"}}),
    ];
    let path = "/{index}/_search?filter_path=hits.hits._id,hits.hits.sort,hits.hits.fields,error.root_cause.type,error.root_cause.reason";
    all(&mut t, path, &bodies).await;
    assert_json_snapshot!(t.finish().await);
}

/// Without objects, whose hidden documents OpenSearch counts in the background (ADR 0217).
#[tokio::test]
async fn significant_numbers() {
    let mut t = Transcript::create("metadata-significant", &json!({})).await;
    for n in 0..4 {
        let path = format!("/{{index}}/_doc/{n}?refresh=true");
        t.setup("PUT", &path, &json!({"n": n}).to_string()).await;
    }
    let body = json!({"size": 0, "query": {"term": {"_seq_no": 2}}, "aggs": {
        "a": {"significant_terms": {"field": "_seq_no", "min_doc_count": 1}},
    }});
    let path = "/{index}/_search?filter_path=aggregations";
    all(&mut t, path, &[body]).await;
    assert_json_snapshot!(t.finish().await);
}

/// What `must_not` names by its id stays.
#[tokio::test]
async fn deletes_and_counts() {
    let mut t = documents("metadata-deletes").await;
    let but_one = json!({"query": {"bool": {"must_not": [{"term": {"_id": "1"}}]}}}).to_string();
    let every = "/{index}/_search?filter_path=hits.hits._id";
    t.send("POST", "/{index}/_count?filter_path=count", Some(&but_one))
        .await;
    let delete = "/{index}/_delete_by_query?refresh=true&filter_path=deleted";
    t.send("POST", delete, Some(&but_one)).await;
    t.send("GET", every, None).await;
    let other = json!({"query": {"term": {"_index": "other"}}}).to_string();
    t.send("POST", delete, Some(&other)).await;
    t.send("GET", every, None).await;
    assert_json_snapshot!(t.finish().await);
}
