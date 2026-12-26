//! A `terms` that shows a few of its many values, with others inside (ADR 0290). OpenSearch collects what is inside for the
//! shown buckets alone, unless `collect_mode` says otherwise.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/terms/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
};

/// 600 visits in three segments: 41 keywords and 37 numbers, one in ten visits without them.
async fn visits() -> String {
    let name = unique_name("waiting");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "k": {"type": "keyword"}, "n": {"type": "integer"}, "g": {"type": "keyword"}, "x": {"type": "double"},
        "t": {"type": "text"}, "o": {"type": "nested", "properties": {"p": {"type": "integer"}}},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), 200);
    for part in 0..3 {
        let mut lines = String::new();
        for id in part * 200..(part + 1) * 200 {
            let words = ["red mug", "blue cup", "red cup"][id % 3];
            let quarters = f64::from(u32::try_from(id % 13).unwrap()) / 4.0;
            let mut visit = json!({"g": format!("g{}", id % 4), "x": quarters, "t": words, "o": [{"p": id % 5}, {"p": id % 7}]});
            if id % 10 != 0 {
                visit["k"] = json!(format!("k{:02}", id * id % 41));
                visit["n"] = json!(id * 7 % 37);
            }
            writeln!(
                lines,
                "{}\n{visit}",
                json!({"index": {"_id": id.to_string()}})
            )
            .unwrap();
        }
        let path = format!("/{name}/_bulk?refresh=true");
        assert_eq!(ok("POST", &path, Some(&lines)).await["errors"], false);
    }
    name
}

#[tokio::test]
async fn shown_buckets_have_what_is_inside() {
    let name = visits().await;
    let sum = json!({"sum": {"field": "x"}});
    let outer = [
        json!({"field": "k", "size": 3}),
        json!({"field": "n", "size": 3, "order": {"_key": "desc"}}),
        json!({"field": "k", "size": 2, "order": {"_count": "asc"}, "min_doc_count": 5}),
        json!({"field": "k", "size": 2, "collect_mode": "depth_first"}),
        json!({"field": "k", "size": 2, "order": {"s": "desc"}}),
    ];
    let inside = [
        json!({"stats": {"field": "n"}}),
        json!({"cardinality": {"field": "k"}}),
        json!({"terms": {"field": "n", "size": 2}, "aggs": {"z": {"terms": {"field": "g"}}}}),
        json!({"filter": {"match": {"t": "red"}}, "aggs": {"z": sum}}),
        json!({"nested": {"path": "o"}, "aggs": {"z": {"filter": {"range": {"o.p": {"gte": 3}}}}}}),
        json!({"top_hits": {"size": 1, "sort": [{"x": "desc"}, {"n": "asc"}], "_source": ["k"]}}),
        json!({"cumulative_sum": {"buckets_path": "s"}}),
        json!({"bucket_sort": {"sort": [{"s": "asc"}], "size": 1}}),
    ];
    let mut answers = Vec::new();
    for body in &outer {
        for inner in &inside {
            let aggs = json!({"x": {"terms": body, "aggs": {"y": inner, "s": sum}}});
            let search = json!({"size": 0, "query": {"range": {"x": {"gt": 0}}}, "aggs": aggs});
            let path = format!("/{name}/_search");
            let (status, mut answer) =
                crate::call::call("POST", &path, Some(&search.to_string())).await;
            let shown = answer["aggregations"].take();
            answers.push(json!([aggs, status.as_u16(), comparable(shown)]));
        }
    }
    assert_json_snapshot!(answers);
    delete_index_quietly(&name).await;
}

/// `shown` without the name of the index, which differs from run to run, and without the greatest error of the counts: they
/// are exact here, but OpenSearch gives -1 for some orders (ADR 0009).
fn comparable(mut shown: Value) -> Value {
    match &mut shown {
        Value::Object(fields) => {
            fields.remove("_index");
            fields.remove("doc_count_error_upper_bound");
            for value in fields.values_mut() {
                *value = comparable(value.take());
            }
        }
        Value::Array(items) => {
            for item in items {
                *item = comparable(item.take());
            }
        }
        _ => {}
    }
    shown
}
