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
