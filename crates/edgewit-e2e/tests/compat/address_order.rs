//! `composite` orders addresses by their bytes, and `multi_terms` dates by their time too, not by how they are written, as OpenSearch 3.10.1 has
//! it (ADR 0242). <https://docs.opensearch.org/3.10/aggregations/bucket/composite/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const IN_ORDER: [&str; 5] = ["::a", "9.0.0.1", "10.0.0.2", "10.0.0.10", "2001:db8::1"];
/// One for each address.
const DAYS: [&str; 5] = [
    "03/03/2025",
    "05/01/2026",
    "04/02/2026",
    "02/03/2026",
    "01/04/2026",
];

/// The keys of the buckets of `agg` over one document for each address.
async fn keys(agg: Value) -> Vec<Value> {
    let index = unique_name("address-order");
    let mappings = json!({"mappings": {"properties": {"ip": {"type": "ip"}, "n": {"type": "integer"},
        "d": {"type": "date", "format": "dd/MM/yyyy"}}}});
    put_index(&index, Some(&mappings)).await;
    for (address, day) in IN_ORDER.iter().zip(DAYS) {
        let document = json!({"ip": address, "d": day, "n": 1}).to_string();
        call(
            "POST",
            &format!("/{index}/_doc?refresh=true"),
            Some(&document),
        )
        .await;
    }
    let body = json!({"size": 0, "aggs": {"x": agg}}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;
    let buckets = answer["aggregations"]["x"]["buckets"].as_array().cloned();
    let keys = buckets.unwrap_or_default().into_iter().map(|bucket| {
        let key = &bucket["key"];
        if key.is_array() {
            key[0].clone()
        } else {
            key["ip"].clone()
        }
    });
    keys.collect()
}

#[rstest]
#[case::ascending("asc", None, &[0, 1, 2, 3, 4])]
#[case::descending("desc", None, &[4, 3, 2, 1, 0])]
#[case::after("asc", Some("10.0.0.2"), &[3, 4])]
#[case::after_descending("desc", Some("10.0.0.10"), &[2, 1, 0])]
#[tokio::test]
async fn pages_of_a_composite(
    #[case] order: &str,
    #[case] after: Option<&str>,
    #[case] expected: &[usize],
) {
    let mut composite = json!({"sources": [{"ip": {"terms": {"field": "ip", "order": order}}}]});
    if let Some(after) = after {
        composite["after"] = json!({"ip": after});
    }
    let expected: Vec<Value> = expected
        .iter()
        .map(|place| json!(IN_ORDER[*place]))
        .collect();
    assert_eq!(keys(json!({"composite": composite})).await, expected);
}

#[tokio::test]
async fn buckets_of_multi_terms() {
    let terms = json!([{"field": "ip"}, {"field": "n"}]);
    assert_eq!(
        keys(json!({"multi_terms": {"terms": terms}})).await,
        IN_ORDER
    );
}
