//! `slice`: a scroll or point in time read in `max` separate parts, each document in exactly the part OpenSearch puts
//! it in: by the hash of its `_id` (or of a numeric `field`) on one shard, by whole shards where there are enough.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/scroll/>

use std::fmt::Write as _;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index on `shards` shards holding documents `1` to `count`, each with `n` its number, refreshed.
async fn numbered(prefix: &str, shards: u32, count: u32) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": shards, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "long"}, "k": {"type": "keyword"}}},
    });
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    let mut bulk = String::new();
    for n in 1..=count {
        let action = json!({"index": {"_index": name, "_id": n.to_string()}});
        let source = json!({"n": n, "k": format!("k{n}")});
        writeln!(bulk, "{action}\n{source}").expect("a String takes any text");
    }
    ok("POST", "/_bulk?refresh=true", Some(&bulk)).await;
    name
}

fn ids(page: &Value) -> Vec<u32> {
    let mut ids: Vec<u32> = page["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| {
            hit["_id"]
                .as_str()
                .and_then(|id| id.parse().ok())
                .expect("a number")
        })
        .collect();
    ids.sort_unstable();
    ids
}

/// The documents of each slice of a scroll over `name`.
async fn scrolled(name: &str, max: u32, field: Option<&str>) -> Vec<Vec<u32>> {
    let mut slices = Vec::new();
    for id in 0..max {
        let mut slice = json!({"id": id, "max": max});
        if let Some(field) = field {
            slice["field"] = json!(field);
        }
        let body = json!({"size": 100, "slice": slice}).to_string();
        let page = ok("POST", &format!("/{name}/_search?scroll=1m"), Some(&body)).await;
        slices.push(ids(&page));
    }
    slices
}

#[tokio::test]
async fn scroll_slices_split_one_shard_by_id_and_by_field() {
    let name = numbered("slice-one", 1, 20).await;
    let by_id = scrolled(&name, 3, None).await;
    let by_n = scrolled(&name, 2, Some("n")).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        by_id,
        [
            vec![2, 3, 4, 6, 7, 12, 20],
            vec![1, 5, 8, 10, 11, 13, 15, 17, 18],
            vec![9, 14, 16, 19],
        ]
    );
    assert_eq!(
        by_n,
        [
            vec![3, 4, 5, 6, 7, 9, 10, 12, 13, 14],
            vec![1, 2, 8, 11, 15, 16, 17, 18, 19, 20],
        ]
    );
}

#[tokio::test]
async fn scroll_slices_split_shards_whole_or_in_parts() {
    let name = numbered("slice-three", 3, 12).await;
    let fewer = scrolled(&name, 2, None).await;
    let more = scrolled(&name, 5, None).await;
    delete_index_quietly(&name).await;
    assert_eq!(fewer, [vec![1, 5, 6, 7, 8, 9, 11], vec![2, 3, 4, 10, 12]]);
    assert_eq!(
        more,
        [
            vec![5, 7],
            vec![3, 4, 10, 12],
            vec![1, 6, 8, 9, 11],
            vec![],
            vec![2],
        ]
    );
}

#[tokio::test]
async fn a_point_in_time_slices_as_a_scroll_does() {
    let name = numbered("slice-pit", 1, 20).await;
    let opened = ok(
        "POST",
        &format!("/{name}/_search/point_in_time?keep_alive=1m"),
        None,
    )
    .await;
    let pit = opened["pit_id"].clone();
    let mut slices = Vec::new();
    for id in 0..3 {
        let body = json!({"size": 100, "pit": {"id": pit}, "slice": {"id": id, "max": 3}});
        slices.push(ids(&ok("POST", "/_search", Some(&body.to_string())).await));
    }
    let freed = json!({"pit_id": [pit]}).to_string();
    ok("DELETE", "/_search/point_in_time", Some(&freed)).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        slices,
        [
            vec![2, 3, 4, 6, 7, 12, 20],
            vec![1, 5, 8, 10, 11, 13, 15, 17, 18],
            vec![9, 14, 16, 19],
        ]
    );
}

#[rstest]
#[case::outside_a_scroll(
    500,
    "",
    r#"{"slice":{"id":0,"max":2}}"#,
    "search_phase_execution_exception",
    "search_exception",
    "`slice` cannot be used outside of a scroll context or PIT context"
)]
#[case::max_of_one(
    400,
    "?scroll=1m",
    r#"{"slice":{"id":0,"max":1}}"#,
    "x_content_parse_exception",
    "x_content_parse_exception",
    "[1:24] [slice] failed to parse field [max]"
)]
#[case::id_not_below_max(
    400,
    "?scroll=1m",
    r#"{"slice":{"id":2,"max":2}}"#,
    "x_content_parse_exception",
    "x_content_parse_exception",
    "[1:24] [slice] failed to parse field [max]"
)]
#[case::negative_id(
    400,
    "?scroll=1m",
    r#"{"slice":{"id":-1,"max":2}}"#,
    "x_content_parse_exception",
    "x_content_parse_exception",
    "[1:16] [slice] failed to parse field [id]"
)]
#[case::unknown_key(
    400,
    "?scroll=1m",
    r#"{"slice":{"id":0,"max":2,"foo":1}}"#,
    "x_content_parse_exception",
    "x_content_parse_exception",
    "[1:26] [slice] unknown field [foo]"
)]
#[case::missing_field(
    400,
    "?scroll=1m",
    r#"{"slice":{"id":0,"max":2,"field":"nope"}}"#,
    "search_phase_execution_exception",
    "illegal_argument_exception",
    "field nope not found"
)]
#[case::keyword_field(
    400,
    "?scroll=1m",
    r#"{"slice":{"id":0,"max":2,"field":"k"}}"#,
    "search_phase_execution_exception",
    "illegal_argument_exception",
    "cannot load numeric doc values on k"
)]
#[tokio::test]
async fn bad_slices_are_refused_as_opensearch_refuses_them(
    #[case] code: u16,
    #[case] scroll: &str,
    #[case] body: &str,
    #[case] kind: &str,
    #[case] root: &str,
    #[case] reason: &str,
) {
    let name = numbered("slice-bad", 1, 2).await;
    let (status, answer) = call("POST", &format!("/{name}/_search{scroll}"), Some(body)).await;
    delete_index_quietly(&name).await;
    assert_eq!(status.as_u16(), code, "{answer}");
    assert_eq!(answer["error"]["type"], kind, "{answer}");
    assert_eq!(answer["error"]["root_cause"][0]["type"], root, "{answer}");
    assert_eq!(
        answer["error"]["root_cause"][0]["reason"], reason,
        "{answer}"
    );
}
