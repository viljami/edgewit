//! What `_validate/query` and `_explain` show for the queries on each type of field.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/validate/>

use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index with a field of each type, and some that keep no doc values, are not indexed or have no norms.
async fn index() -> String {
    let index = unique_name("queries-shown");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "t": {"type": "text"},
            "u": {"type": "text", "norms": false},
            "m": {"type": "match_only_text"},
            "k": {"type": "keyword"},
            "byte": {"type": "byte"},
            "long": {"type": "long"},
            "unsigned": {"type": "unsigned_long"},
            "float": {"type": "float"},
            "half": {"type": "half_float"},
            "double": {"type": "double"},
            "scaled": {"type": "scaled_float", "scaling_factor": 100},
            "flag": {"type": "boolean"},
            "date": {"type": "date"},
            "nanos": {"type": "date_nanos"},
            "ip": {"type": "ip"},
            "wild": {"type": "wildcard"},
            "points": {"type": "integer", "doc_values": false},
            "address": {"type": "ip", "doc_values": false},
            "column": {"type": "short", "index": false},
            "word": {"type": "keyword", "index": false},
            "object": {"properties": {"a": {"type": "text"}, "b": {"type": "long", "doc_values": false}}}
        }}
    });
    put_index(&index, Some(&body)).await;
    index
}

async fn shown(index: &str, query: &Value) -> Value {
    let body = json!({"query": query}).to_string();
    let path = format!("/{index}/_validate/query?explain=true");
    let (_, valid) = call("POST", &path, Some(&body)).await;
    valid["explanations"][0]["explanation"].clone()
}

/// Values stand in the points as written, and in the doc values as the numbers that sort there.
#[rstest]
#[case::numbers("numbers", json!([
    {"term": {"byte": 5}}, {"term": {"byte": 5.5}}, {"term": {"byte": 500}},
    {"terms": {"byte": [5.5, 3]}}, {"terms": {"byte": [5.5]}},
    {"range": {"byte": {"gt": 1.5, "lt": 9.5}}}, {"range": {"byte": {"gte": -1.5, "lte": -0.5}}}, {"range": {"byte": {}}},
    {"term": {"long": -7}}, {"terms": {"long": [20, 15, 1, 5, 20]}}, {"range": {"long": {"gt": 9}}},
    {"range": {"long": {"gt": 9_223_372_036_854_775_807_i64}}},
    {"range": {"long": {"gte": 1, "boost": 2}}},
    {"term": {"unsigned": 18_446_744_073_709_551_615_u64}}, {"terms": {"unsigned": [5, 3]}}, {"range": {"unsigned": {"gt": 1}}},
    {"term": {"scaled": 1.239}}, {"terms": {"scaled": [1.5, 2]}}, {"range": {"scaled": {"gt": 1.239, "lt": 2.001}}}
]))]
#[case::fractions("fractions", json!([
    {"term": {"float": 1.1}}, {"term": {"float": 16_777_216}}, {"terms": {"float": [1.1, 2]}},
    {"range": {"float": {"gt": 1.1}}}, {"range": {"float": {"gte": -0.1, "lt": 0}}},
    {"term": {"half": 0.1}}, {"term": {"half": -2}}, {"range": {"half": {"lt": 3}}},
    {"range": {"half": {"gt": -2, "lt": 0}}}, {"range": {"half": {"gt": 0}}}, {"terms": {"half": [65504]}},
    {"term": {"double": -0.5}}, {"term": {"double": 1e21}}, {"range": {"double": {"gt": 0.1, "lt": 0.3}}}
]))]
#[case::flags("flags", json!([
    {"term": {"flag": true}}, {"term": {"flag": "false"}}, {"terms": {"flag": [true, true]}}, {"terms": {"flag": [true, false]}},
    {"range": {"flag": {"gt": false}}}, {"range": {"flag": {"lt": true}}}, {"range": {"flag": {"gte": false}}},
    {"range": {"flag": {"lte": false}}}, {"range": {"flag": {"gt": false, "lt": true}}}, {"range": {"flag": {}}}
]))]
#[case::dates("dates", json!([
    {"term": {"date": "2026-01-02"}}, {"term": {"date": 0}}, {"terms": {"date": ["2026-01-02", "2026"]}},
    {"range": {"date": {"gt": "2020||/M", "lte": "2021||/M"}}},
    {"range": {"date": {"gte": "2020", "lt": "2021", "format": "yyyy"}}},
    {"range": {"date": {"gte": "2020-01-01", "time_zone": "+02:00"}}},
    {"term": {"nanos": "2026-01-02"}}, {"range": {"nanos": {"lt": "2026-01-02"}}}
]))]
#[case::addresses("addresses", json!([
    {"term": {"ip": "10.0.0.1"}}, {"term": {"ip": "::1"}}, {"term": {"ip": "10.0.0.0/8"}}, {"terms": {"ip": ["10.0.0.1"]}},
    {"range": {"ip": {"gt": "10.0.0.1", "lt": "10.0.0.9"}}}, {"range": {"ip": {"gte": "10.0.0.0"}}}, {"range": {"ip": {"lt": "::"}}},
    {"term": {"address": "2001:db8::1"}}, {"terms": {"address": ["10.0.0.1", "::1"]}}
]))]
#[case::parts("parts", json!([
    {"term": {"points": 3}}, {"terms": {"points": [5, 1]}}, {"range": {"points": {"gte": 1}}}, {"exists": {"field": "points"}},
    {"term": {"column": 5}}, {"terms": {"column": [5, 1]}}, {"range": {"column": {"lt": 5}}}, {"exists": {"field": "column"}},
    {"term": {"word": "ab"}}, {"terms": {"word": ["b", "a"]}}, {"range": {"word": {"gt": "a", "lt": "c"}}},
    {"exists": {"field": "t"}}, {"exists": {"field": "u"}}, {"exists": {"field": "object"}}, {"exists": {"field": "object.*"}},
    {"exists": {"field": "_id"}}
]))]
#[case::ids("ids", json!([
    {"ids": {"values": ["b", "a-b", "12"]}}, {"ids": {"values": []}}, {"term": {"_id": "abcd"}}, {"terms": {"_id": ["2", "1"]}},
    {"term": {"wild": "hello"}}, {"terms": {"wild": ["a", "b"]}}, {"prefix": {"wild": "ab"}}, {"wildcard": {"wild": "h*"}},
    {"regexp": {"wild": {"value": "a.*b", "boost": 2}}}
]))]
#[case::unmapped("unmapped", json!([
    {"match": {"no": {"query": "a", "boost": 2}}}, {"match_phrase": {"no": "a b"}}, {"match_phrase_prefix": {"no": "a"}},
    {"match_bool_prefix": {"no": "a"}}, {"multi_match": {"query": "a", "fields": ["no", "none"]}},
    {"term": {"no": {"value": "a", "boost": 2}}}, {"terms": {"no": ["a"]}}, {"terms": {"k": []}}, {"range": {"no": {"gte": 1}}},
    {"prefix": {"no": "a"}}, {"wildcard": {"no": "a"}}, {"regexp": {"no": "a"}}, {"fuzzy": {"no": "a"}}, {"exists": {"field": "no"}},
    {"term": {"object": "a"}}, {"match": {"object": "a"}}, {"nested": {"path": "no", "ignore_unmapped": true, "query": {"match_all": {}}}}
]))]
#[case::fields("fields", json!([
    {"multi_match": {"query": "a b", "fields": ["t"]}}, {"multi_match": {"query": "a b", "fields": ["t^2"], "boost": 3}},
    {"multi_match": {"query": "a b", "fields": ["t^2", "u"], "boost": 3}}, {"multi_match": {"query": "a", "fields": ["t", "no"]}},
    {"multi_match": {"query": "a b", "fields": ["t", "u"], "tie_breaker": 0.3}},
    {"multi_match": {"query": "a b", "fields": ["t", "u"], "minimum_should_match": 2}},
    {"multi_match": {"query": "a b", "fields": ["t", "u"], "type": "most_fields"}},
    {"multi_match": {"query": "a b", "fields": ["t", "u"], "type": "phrase"}},
    {"multi_match": {"query": "a b", "fields": ["t", "u"], "type": "phrase_prefix"}},
    {"multi_match": {"query": "a b", "fields": ["t", "u"], "type": "bool_prefix"}},
    {"multi_match": {"query": "a", "fields": ["t", "u"], "type": "cross_fields"}},
    {"multi_match": {"query": "a b", "fields": ["t^3", "u"], "type": "cross_fields", "operator": "and"}},
    {"multi_match": {"query": "", "fields": ["t", "u"]}}, {"bool": {"must": {"multi_match": {"query": "a b", "fields": ["t"]}}}},
    {"bool": {"must": {"multi_match": {"query": "a b", "fields": ["t", "u"]}}}}, {"match_phrase": {"m": "a b"}}
]))]
#[case::lenient("lenient", json!([
    {"match": {"byte": {"query": "x", "lenient": true}}}, {"match": {"double": {"query": "x", "lenient": true}}},
    {"match": {"date": {"query": "x", "lenient": true}}}, {"match": {"flag": {"query": "x", "lenient": true}}},
    {"match": {"ip": {"query": "x", "lenient": true}}}, {"multi_match": {"query": "x", "fields": ["long", "t"], "lenient": true}}
]))]
#[case::empty("empty", json!([
    {"bool": {}}, {"bool": {"boost": 3}}, {"bool": {"must": {"bool": {}}}}, {"dis_max": {"queries": [{"bool": {}}]}},
    {"bool": {"must_not": [{"term": {"k": "a"}}, {"term": {"t": "b"}}], "boost": 2}},
    {"bool": {"filter": {"bool": {"must_not": {"term": {"t": "b"}}}}}}
]))]
#[tokio::test]
async fn queries_are_shown_as_built(#[case] name: &str, #[case] queries: Value) {
    let index = index().await;
    let mut found = Map::new();
    for query in queries.as_array().unwrap() {
        found.insert(query.to_string(), shown(&index, query).await);
    }
    delete_index_quietly(&index).await;
    insta::with_settings!({snapshot_suffix => name}, {
        insta::assert_json_snapshot!(found);
    });
}

/// A range that ends with the current moment says so.
#[tokio::test]
async fn date_math_with_now_is_named() {
    let index = index().await;
    let query = json!({"range": {"date": {"gte": "2020-01-01", "lt": "now"}}});
    let shown = shown(&index, &query).await;
    delete_index_quietly(&index).await;
    let start = "ApproximateScoreQuery(originalQuery=DateRangeIncludingNowQuery(IndexOrDocValuesQuery(\
                 indexQuery=date:[1577836800000 TO ";
    assert!(shown.as_str().unwrap().starts_with(start), "{shown}");
}

/// Each of the three parameters shows the query.
#[rstest]
#[case::explain("explain=true", json!({"index": "", "valid": true, "explanation": "ConstantScore(k:a)"}))]
#[case::rewrite("rewrite=true", json!({"index": "", "valid": true, "explanation": "ConstantScore(k:a)"}))]
#[case::all_shards("all_shards=true", json!({"index": "", "shard": 0, "valid": true, "explanation": "ConstantScore(k:a)"}))]
#[case::none("rewrite=false", Value::Null)]
#[tokio::test]
async fn parameters_that_show_the_query(#[case] parameter: &str, #[case] mut expected: Value) {
    let index = index().await;
    let path = format!("/{index}/_validate/query?{parameter}");
    let body = json!({"query": {"term": {"k": "a"}}}).to_string();
    let (_, valid) = call("POST", &path, Some(&body)).await;
    delete_index_quietly(&index).await;
    if expected.is_object() {
        expected["index"] = index.into();
    }
    assert_eq!(valid["explanations"][0], expected);
}

/// `_explain` names the part of a query that looked at the document, or the reason that none matches.
#[tokio::test]
async fn an_explanation_names_what_ran() {
    let index = index().await;
    let document =
        json!({"t": "quick fox", "u": "quick", "byte": 5, "k": "a", "points": 3}).to_string();
    let (status, _) = call(
        "PUT",
        &format!("/{index}/_doc/1?refresh=true"),
        Some(&document),
    )
    .await;
    assert_eq!(status, 201);
    let mut found = Map::new();
    for query in [
        json!({"match_all": {}}),
        json!({"match_all": {"boost": 2}}),
        json!({"range": {"byte": {"gte": 1}}}),
        json!({"range": {"byte": {"gte": 9}}}),
        json!({"term": {"k": {"value": "a", "boost": 2}}}),
        json!({"ids": {"values": ["1"]}}),
        json!({"match": {"no": "a"}}),
        json!({"term": {"no": "a"}}),
        json!({"match": {"t": ""}}),
        json!({"match": {"t": "dog"}}),
        json!({"term": {"t": "dog"}}),
        json!({"match_phrase": {"t": "fox quick"}}),
        json!({"match_phrase": {"t": "fox dog"}}),
        json!({"match_phrase_prefix": {"t": "fox qui"}}),
        json!({"match_phrase_prefix": {"t": "dog qui"}}),
        json!({"multi_match": {"query": "dog", "fields": ["t", "u"]}}),
        json!({"multi_match": {"query": "dog", "fields": ["t"]}}),
        json!({"multi_match": {"query": "dog", "fields": ["no"]}}),
        json!({"dis_max": {"queries": [{"term": {"t": "dog"}}, {"term": {"t": "cat"}}]}}),
        json!({"boosting": {"positive": {"match": {"t": "dog"}}, "negative": {"term": {"k": "a"}}, "negative_boost": 0.5}}),
        json!({"function_score": {"query": {"match": {"t": "dog"}}}}),
    ] {
        let body = json!({"query": query}).to_string();
        let (_, explained) = call("POST", &format!("/{index}/_explain/1"), Some(&body)).await;
        found.insert(
            query.to_string(),
            explained["explanation"]["description"].clone(),
        );
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(found);
}
