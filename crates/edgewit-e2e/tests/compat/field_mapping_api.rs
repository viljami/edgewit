//! `GET /{index}/_mapping/field/{fields}` as OpenSearch 3.10.1 answers it (ADR 0206), and the index options of the
//! requests that show mappings.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-field-mapping/>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::transcript::Transcript;

fn index() -> Value {
    json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {
            "_routing": {"required": true},
            "properties": {
                "title": {"type": "text", "fields": {
                    "raw": {"type": "keyword", "ignore_above": 20},
                    "folded": {"type": "text", "analyzer": "simple"}
                }},
                "day": {"type": "date", "format": "yyyy-MM-dd", "meta": {"unit": "day"}},
                "count": {"type": "long", "null_value": 0, "fields": {"word": {"type": "keyword"}}},
                "number": {"type": "alias", "path": "count"},
                "labels": {"type": "flat_object"},
                "empty": {"type": "object"},
                "user": {"properties": {
                    "name": {"type": "keyword"},
                    "home": {"properties": {"city": {"type": "text"}}}
                }},
                "lines": {"type": "nested", "properties": {"n": {"type": "integer"}}}
            }
        }
    })
}

/// The answers to a `GET` of each path, on an index with every shape of field.
async fn answers(paths: &[&str]) -> Value {
    let mut log = Transcript::create("field-mapping", &index()).await;
    for path in paths {
        log.send("GET", path, None).await;
    }
    log.finish().await
}

#[tokio::test]
async fn fields_by_name() {
    let steps = answers(&[
        "/{index}/_mapping/field/title",
        "/{index}/_mapping/field/title.raw",
        "/{index}/_mapping/field/count.word,day",
        "/{index}/_mapping/field/user.home.city",
        "/{index}/_mapping/field/lines.n",
        "/{index}/_mapping/field/number,labels",
    ])
    .await;

    assert_json_snapshot!(steps);
}

#[tokio::test]
async fn names_that_are_no_field() {
    let steps = answers(&[
        "/{index}/_mapping/field/user",
        "/{index}/_mapping/field/empty,lines",
        "/{index}/_mapping/field/raw",
        "/{index}/_mapping/field/TITLE",
        "/{index}/_mapping/field/labels.a",
        "/{index}/_mapping/field/nope,",
        "/{index}/_mapping/field/%20day",
        "/{index}/_mapping/field/_all",
    ])
    .await;

    assert_json_snapshot!(steps);
}

#[tokio::test]
async fn fields_by_pattern() {
    let steps = answers(&[
        "/{index}/_mapping/field/*",
        "/{index}/_mapping/field/title*",
        "/{index}/_mapping/field/*.*,day",
        "/{index}/_mapping/field/_r*,_source",
    ])
    .await;

    assert_json_snapshot!(steps);
}

/// Every type with the parameters that it leaves at their defaults, and fields that set some.
#[tokio::test]
async fn fields_with_their_defaults() {
    let types = [
        "keyword",
        "text",
        "long",
        "integer",
        "short",
        "byte",
        "double",
        "float",
        "half_float",
        "unsigned_long",
        "boolean",
        "date",
        "date_nanos",
        "ip",
        "geo_point",
        "geo_shape",
        "binary",
        "wildcard",
        "rank_feature",
        "rank_features",
        "search_as_you_type",
        "flat_object",
        "match_only_text",
        "integer_range",
        "long_range",
        "float_range",
        "double_range",
        "date_range",
        "ip_range",
        "completion",
    ];
    let mut properties: serde_json::Map<String, Value> = types
        .into_iter()
        .map(|kind| (kind.to_owned(), json!({ "type": kind })))
        .collect();
    let more = json!({
        "english": {"type": "text", "analyzer": "english", "fields": {
            "raw": {"type": "keyword", "ignore_above": 5, "null_value": "x"},
            "simple": {"type": "text", "search_analyzer": "simple"},
        }},
        "stored": {"type": "text", "norms": false, "store": true, "boost": 2, "fielddata": true, "search_quote_analyzer": "simple",
            "analyzer": "standard", "search_analyzer": "standard"},
        "scaled": {"type": "scaled_float", "scaling_factor": 10, "coerce": true},
        "day": {"type": "date", "format": "yyyy-MM-dd", "locale": "fr", "ignore_malformed": false},
        "words": {"type": "token_count", "analyzer": "standard"},
        "always": {"type": "constant_keyword", "value": "a"},
        "other": {"type": "alias", "path": "day"},
        "family": {"type": "join", "relations": {"parent": "child"}},
        "lines": {"type": "nested", "properties": {"n": {"type": "integer", "index": false}}},
    });
    properties.extend(more.as_object().unwrap().clone());
    let index = json!({
        "settings": {"index.mapping.ignore_malformed": true, "index.mapping.coerce": false},
        "mappings": {"properties": properties},
    });
    let mut log = Transcript::create("field-mapping", &index).await;
    log.send(
        "GET",
        "/{index}/_mapping/field/*?include_defaults=true",
        None,
    )
    .await;
    assert_json_snapshot!(log.finish().await);
}

#[tokio::test]
async fn an_index_without_a_mapping_has_no_fields() {
    let mut log = Transcript::create("field-mapping", &json!({})).await;
    log.send("GET", "/{index}/_mapping/field/*", None).await;

    assert_json_snapshot!(log.finish().await);
}

#[rstest]
#[case::field_mapping("mapping_of_a_field", "/_mapping/field/day")]
#[case::mapping("mapping", "/_mapping")]
#[case::index("index", "")]
#[tokio::test]
async fn index_options(#[case] name: &str, #[case] end: &str) {
    let mut log = Transcript::create("field-mapping", &json!({})).await;
    for start in [
        "{index}-no",
        "{index}-no*",
        "{index}-no?ignore_unavailable=true",
        "{index}-no?ignore_unavailable=false",
        "{index}-no*?allow_no_indices=false",
        "{index}-no*?allow_no_indices=true",
        "{index}-no?ignore_unavailable=x",
        "{index}-no?allow_no_indices=x",
        "{index}*?expand_wildcards=x",
        "{index}-no?local=true",
        "{index}-no?local=x",
        "{index}-no?foo=1",
    ] {
        let (target, query) = start.split_once('?').unwrap_or((start, "pretty=false"));
        log.send("GET", &format!("/{target}{end}?{query}"), None)
            .await;
    }

    let steps = log.finish().await;
    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("index_options", steps);
    });
}

#[tokio::test]
async fn requests_that_are_refused() {
    let mut log = Transcript::create("field-mapping", &index()).await;
    for path in [
        "/{index}/_mapping/field/day?include_defaults=x",
        "/{index}/_mapping/field/day?cluster_manager_timeout=1s",
        "/_mapping/field/day?cluster_manager_timeout=1s",
    ] {
        log.send("GET", path, None).await;
    }

    assert_json_snapshot!(log.finish().await);
}
