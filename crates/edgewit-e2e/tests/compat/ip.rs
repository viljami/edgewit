//! `ip` fields: IPv4 and IPv6 addresses, searched by address, CIDR block and range, sorted and aggregated in address
//! order, and shown as OpenSearch writes them.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/ip/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index with an `ip` field `addr` and four documents, IPv4, IPv6 and a mapped IPv4 among them.
async fn addresses() -> String {
    let name = unique_name("ip");
    let body = json!({"mappings": {"properties": {"addr": {"type": "ip"}, "n": {"type": "long"}}}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = [
        r#"{"index":{"_id":"1"}}"#,
        r#"{"addr":"192.168.1.10","n":1}"#,
        r#"{"index":{"_id":"2"}}"#,
        r#"{"addr":"10.0.0.2","n":2}"#,
        r#"{"index":{"_id":"3"}}"#,
        r#"{"addr":"2001:db8::1","n":3}"#,
        r#"{"index":{"_id":"4"}}"#,
        r#"{"addr":["10.0.0.10","::ffff:9.9.9.9"],"n":4}"#,
        "",
    ]
    .join("\n");
    let answer = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");
    name
}

fn ids(answer: &Value) -> Vec<&str> {
    let mut ids: Vec<&str> = answer["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

#[rstest]
#[case::address(json!({"term": {"addr": "10.0.0.2"}}), &["2"])]
#[case::mapped_address(json!({"term": {"addr": "9.9.9.9"}}), &["4"])]
#[case::v4_block(json!({"term": {"addr": "10.0.0.0/8"}}), &["2", "4"])]
#[case::v6_block(json!({"term": {"addr": "2001:db8::/32"}}), &["3"])]
#[case::terms(json!({"terms": {"addr": ["10.0.0.2", "2001:db8::/32"]}}), &["2", "3"])]
#[case::range(json!({"range": {"addr": {"gte": "10.0.0.0", "lt": "192.168.1.10"}}}), &["2", "4"])]
#[case::match_query(json!({"match": {"addr": "192.168.1.10"}}), &["1"])]
#[case::query_string(json!({"query_string": {"query": "addr:10.0.0.2"}}), &["2"])]
#[tokio::test]
async fn a_query_finds_addresses(#[case] query: Value, #[case] expected: &[&str]) {
    let name = addresses().await;

    let answer = ok(
        "POST",
        &format!("/{name}/_search"),
        Some(&json!({"query": query, "_source": false}).to_string()),
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(ids(&answer), expected, "{answer}");
}

#[tokio::test]
async fn addresses_sort_aggregate_and_show_in_address_order() {
    let name = addresses().await;

    let sorted = ok(
        "POST",
        &format!("/{name}/_search"),
        Some(r#"{"sort":[{"addr":"desc"}],"_source":false,"docvalue_fields":["addr"]}"#),
    )
    .await;
    let terms = ok(
        "POST",
        &format!("/{name}/_search"),
        Some(r#"{"size":0,"aggs":{"a":{"terms":{"field":"addr"}},"c":{"cardinality":{"field":"addr"}}}}"#),
    )
    .await;
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=addr"), None).await;

    delete_index_quietly(&name).await;
    let sorts: Vec<&Value> = sorted["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| &hit["sort"][0])
        .collect();
    assert_eq!(
        sorts,
        [
            &json!("2001:db8::1"),
            &json!("192.168.1.10"),
            &json!("10.0.0.10"),
            &json!("10.0.0.2")
        ]
    );
    assert_eq!(
        sorted["hits"]["hits"][3]["fields"]["addr"],
        json!(["10.0.0.2"])
    );
    let keys: Vec<&Value> = terms["aggregations"]["a"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| &bucket["key"])
        .collect();
    assert_eq!(
        keys,
        [
            &json!("9.9.9.9"),
            &json!("10.0.0.2"),
            &json!("10.0.0.10"),
            &json!("192.168.1.10"),
            &json!("2001:db8::1")
        ]
    );
    assert_eq!(terms["aggregations"]["c"]["value"], 5, "{terms}");
    assert_eq!(
        caps["fields"]["addr"],
        json!({"ip": {"type": "ip", "searchable": true, "aggregatable": true}})
    );
}

#[rstest]
#[case::bad_term(
    r#"{"query":{"term":{"addr":"x"}}}"#,
    "search_phase_execution_exception",
    "all shards failed"
)]
#[case::prefix(
    r#"{"query":{"prefix":{"addr":"10"}}}"#,
    "search_phase_execution_exception",
    "all shards failed"
)]
#[case::sum(
    r#"{"size":0,"aggs":{"a":{"sum":{"field":"addr"}}}}"#,
    "search_phase_execution_exception",
    "all shards failed"
)]
#[tokio::test]
async fn a_search_refuses_what_opensearch_refuses(
    #[case] body: &str,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let name = addresses().await;

    let (status, answer) = call("POST", &format!("/{name}/_search"), Some(body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["type"], kind, "{answer}");
    assert_eq!(answer["error"]["reason"], reason, "{answer}");
    let cause = &answer["error"]["root_cause"][0]["reason"];
    let expected = match body {
        _ if body.contains("prefix") => {
            "Can only use prefix queries on keyword and text fields - not on [addr] which is of type [ip]"
        }
        _ if body.contains("sum") => {
            "Field [addr] of type [ip] is not supported for aggregation [sum]"
        }
        _ => "failed to create query: 'x' is not an IP string literal.",
    };
    assert_eq!(cause, expected, "{answer}");
}

#[rstest]
#[case::word(r#""nope""#, "nope")]
#[case::number("5", "5")]
#[tokio::test]
async fn a_document_with_no_address_is_refused(#[case] value: &str, #[case] preview: &str) {
    let name = addresses().await;

    let answer = refused(
        "PUT",
        &format!("/{name}/_doc/9"),
        Some(&format!(r#"{{"addr":{value}}}"#)),
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(
        answer,
        (
            400,
            "mapper_parsing_exception".to_owned(),
            format!(
                "failed to parse field [addr] of type [ip] in document with id '9'. Preview of field's value: \
                 '{preview}'"
            )
        )
    );
}
