//! `include`, `exclude`, partitions and the other options that choose the buckets of a `terms` aggregation.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/terms/>

use serde_json::{Value, json};

use crate::{
    filter_aggs::{aggregated, index},
    index::delete_index_quietly,
};

/// Each of `terms` with its buckets, as `key: count`, or its error.
async fn buckets(query: Value, terms: Vec<Value>) -> Vec<Value> {
    let index = index().await;
    let mut shown = Vec::new();
    for body in terms {
        let result = aggregated(&index, &query, &json!({"a": {"terms": body}})).await;
        let line = match result["a"]["buckets"].as_array() {
            Some(buckets) => {
                let line = buckets.iter().map(|bucket| {
                    let key = bucket.get("key_as_string").unwrap_or(&bucket["key"]);
                    format!("{key}: {}", bucket["doc_count"])
                });
                json!(line.collect::<Vec<_>>().join(", "))
            }
            None => result,
        };
        shown.push(json!({"terms": body.to_string(), "buckets": line}));
    }
    delete_index_quietly(&index).await;
    shown
}

fn all() -> Value {
    json!({"match_all": {}})
}

fn on(field: &str, name: &str, value: &Value) -> Value {
    json!({"field": field, name: value})
}

#[tokio::test]
async fn regular_expressions_choose_buckets() {
    let include = |regex: &str| on("k", "include", &json!(regex));
    let terms = vec![
        include("a.*"),
        include("A.*|[bB].*"),
        include(""),
        include("~(a.*)"),
        include("@&~(a.*)"),
        include("a("),
        include(&"a".repeat(1001)),
        on("k", "exclude", &json!("a.*")),
        json!({"field": "k", "include": ".*a.*", "exclude": "a.*"}),
        json!({"field": "k", "include": "n.*", "missing": "none"}),
        json!({"field": "zz", "include": "a.*"}),
        on("n", "include", &json!("2")),
        on("ip", "exclude", &json!("10.*")),
    ];
    let mut shown = buckets(all(), terms).await;
    shown[6]["terms"] = json!("a regular expression of 1001 characters");
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn lists_choose_buckets() {
    let shown = buckets(
        all(),
        vec![
            on("k", "include", &json!(["apple", "nope", "banana"])),
            on("k", "exclude", &json!(["apple"])),
            json!({"field": "k", "include": ["apple", "banana"], "exclude": ["apple"]}),
            on("k", "include", &json!([])),
            on("k", "exclude", &json!([])),
            on("n", "include", &json!([2, "3"])),
            on("n", "exclude", &json!([2])),
            on("n", "include", &json!([2.5])),
            on("n", "include", &json!([])),
            on("n", "include", &json!(["x"])),
            on("d", "include", &json!([1.5, 0])),
            on("at", "include", &json!(["2026-01-01"])),
            on("at", "include", &json!([1_767_225_600_000_i64])),
            json!({"field": "at", "format": "dd.MM.yyyy", "include": ["01.01.2026"]}),
            on("b", "include", &json!([true])),
            on("b", "include", &json!([1])),
            on("ip", "include", &json!(["10.0.0.1"])),
            on("ip", "include", &json!(["x"])),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn partitions_choose_buckets() {
    let part = |field: &str, partition: i64, of: i64| {
        let include = json!({"partition": partition, "num_partitions": of});
        json!({"field": field, "include": include, "order": {"_key": "asc"}})
    };
    let mut terms = Vec::new();
    for field in ["k", "n", "d", "at", "ip", "b"] {
        terms.extend((0..3).map(|partition| part(field, partition, 3)));
    }
    insta::assert_json_snapshot!(buckets(all(), terms).await);
}

#[tokio::test]
async fn bodies_that_do_not_fit_are_refused() {
    let shown = buckets(
        all(),
        vec![
            json!({"field": "k", "include": "a.*", "exclude": ["apple"]}),
            json!({"field": "k", "include": ["apple"], "exclude": "a"}),
            json!({"field": "k", "include": {"partition": 0, "num_partitions": 2}, "exclude": "a"}),
            on(
                "k",
                "include",
                &json!({"partition": 2, "num_partitions": 2}),
            ),
            on(
                "k",
                "include",
                &json!({"partition": -1, "num_partitions": 2}),
            ),
            on("k", "include", &json!({"partition": 2})),
            on("k", "include", &json!({"num_partitions": 2})),
            on("k", "include", &json!({"num_partitions": 2, "x": 1})),
            on(
                "k",
                "exclude",
                &json!({"num_partitions": 2, "partition": 0}),
            ),
            on("k", "include", &json!(1)),
            on("k", "include", &json!(null)),
            on("k", "include", &json!([{}])),
            on("k", "execution_hint", &json!("zz")),
            on("k", "collect_mode", &json!("zz")),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

/// `min_doc_count: 0` shows the values no match has, and the options that only tune OpenSearch change nothing.
#[tokio::test]
async fn values_without_documents_show() {
    let red = json!({"match": {"t": "red"}});
    let none = |field: &str| on(field, "min_doc_count", &json!(0));
    let shown = buckets(
        red,
        vec![
            none("k"),
            none("n"),
            none("b"),
            none("ip"),
            json!({"field": "k", "min_doc_count": 0, "include": "a.*"}),
            json!({"field": "k", "collect_mode": "breadth_first", "execution_hint": "map", "shard_min_doc_count": 0}),
            on("k", "value_type", &json!("string")),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

/// The buckets show how far off their counts may be.
#[tokio::test]
async fn buckets_show_their_error() {
    let index = index().await;
    let terms = json!({"field": "k", "size": 2, "show_term_doc_count_error": true});
    let result = aggregated(&index, &all(), &json!({"a": {"terms": terms}})).await;
    delete_index_quietly(&index).await;
    assert_eq!(
        result["a"]["buckets"][0],
        json!({"key": "apple", "doc_count": 2, "doc_count_error_upper_bound": 0})
    );
}

/// A bucket of another aggregation shows them as well, also one without documents.
#[tokio::test]
async fn values_without_documents_show_inside_buckets() {
    let index = index().await;
    let inner = json!({"k": {"terms": {"field": "k", "min_doc_count": 0}}});
    let ranges = json!([{"to": 2}, {"from": 100}]);
    let body = json!({
        "by_boolean": {"terms": {"field": "b"}, "aggs": inner},
        "by_range": {"range": {"field": "n", "ranges": ranges}, "aggs": inner},
        "by_filter": {"filter": {"match": {"t": "red"}}, "aggs": inner},
    });
    let shown = aggregated(&index, &all(), &body).await;
    delete_index_quietly(&index).await;
    let filled = shown["by_range"]["buckets"][1]["k"]["buckets"].as_array();
    assert!(filled.is_some_and(|buckets| !buckets.is_empty()));
    insta::assert_json_snapshot!(shown);
}
