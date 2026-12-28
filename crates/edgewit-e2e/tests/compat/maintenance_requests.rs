//! Requests that look after indices and nodes and that few clients send: `_upgrade`, `_cat/pit_segments`,
//! `_cluster/settings/_describe` and `_blockcache/prune`.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    ism_listed::told,
};

const REFRESHED: &str = "_doc?refresh=true";

/// An index of two shards with a replica of each, and one document.
async fn index(name: &str) -> String {
    let index = unique_name(name);
    let body = json!({"settings": {"number_of_shards": 2, "number_of_replicas": 1}});
    put_index(&index, Some(&body)).await;
    write(&index).await;
    index
}

async fn write(index: &str) {
    let (status, answer) = call("POST", &format!("/{index}/{REFRESHED}"), Some(r#"{"a":1}"#)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

/// The status and the error of a refused request.
async fn refused(method: &str, path: &str, body: Option<&str>) -> (StatusCode, Value) {
    let (status, answer) = call(method, path, body).await;
    (status, told(&answer["error"]))
}

/// The segments' version is that of the library that wrote them: OpenSearch's and Edgewit's differ. OpenSearch counts each
/// primary twice among the successful copies.
#[tokio::test]
async fn an_upgrade_tells_the_version_of_each_index() {
    let (one, other) = (index("upgraded").await, index("upgraded-too").await);
    let path = format!("/{one},{other}/_upgrade?only_ancient_segments=true");
    let mut answer = ok("POST", &path, None).await;

    assert_eq!(answer["_shards"]["total"], 8);
    assert_eq!(answer["_shards"]["failed"], 0);
    for index in [&one, &other] {
        let versions = &mut answer["upgraded_indices"][index];
        let segments = versions["oldest_lucene_segment_version"].take();
        assert!(segments.is_string(), "{segments}");
    }
    let versions = json!({"upgrade_version": "3.10.1", "oldest_lucene_segment_version": null});
    let expected = json!({one.as_str(): versions, other.as_str(): versions});
    assert_eq!(answer["upgraded_indices"], expected);
    delete_index_quietly(&one).await;
    delete_index_quietly(&other).await;
}

#[tokio::test]
async fn nothing_of_a_new_index_waits_for_an_upgrade() {
    let index = index("current").await;
    let mut answer = ok("GET", &format!("/{index}/_upgrade?human"), None).await;

    let size = answer["size_in_bytes"].take();
    assert!(size.as_u64() > Some(0), "{size}");
    assert_eq!(answer["indices"][&index]["size_in_bytes"].take(), size);
    let text = answer["size"].take();
    assert_eq!(answer["indices"][&index]["size"].take(), text);
    let mut sizes = json!({
        "size": null, "size_in_bytes": null,
        "size_to_upgrade": "0b", "size_to_upgrade_in_bytes": 0,
        "size_to_upgrade_ancient": "0b", "size_to_upgrade_ancient_in_bytes": 0,
    });
    let of_index = sizes.clone();
    sizes["indices"] = json!({index.as_str(): of_index});
    assert_eq!(answer, sizes);
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::level("GET", "level=shards", "contains unrecognized parameter: [level]")]
#[case::only_for_an_upgrade(
    "GET",
    "only_ancient_segments=true",
    "contains unrecognized parameter: [only_ancient_segments]"
)]
#[case::no_flag(
    "POST",
    "only_ancient_segments=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[tokio::test]
async fn an_upgrade_refuses_a_wrong_parameter(
    #[case] method: &str,
    #[case] query: &str,
    #[case] reason: &str,
) {
    let (status, error) = refused(method, &format!("/_upgrade?{query}"), None).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    let told = error["reason"].as_str().unwrap_or_default();
    assert!(told.ends_with(reason), "{told}");
}

#[rstest]
#[case::upgrade_status("GET", "_upgrade", "indices")]
#[case::upgrade("POST", "_upgrade", "upgraded_indices")]
#[case::segments("GET", "_segments", "indices")]
#[tokio::test]
async fn an_index_must_be_open(#[case] method: &str, #[case] request: &str, #[case] shown: &str) {
    let index = index("shut").await;
    ok("POST", &format!("/{index}/_close"), None).await;

    let (status, error) = refused(method, &format!("/{index}/{request}"), None).await;
    let closed = (status, &error["type"], &error["reason"]);
    let expected = (json!("index_closed_exception"), json!("closed"));
    assert_eq!(closed, (StatusCode::BAD_REQUEST, &expected.0, &expected.1));
    let (status, error) = refused(method, &format!("/{index}-not/{request}"), None).await;
    let missing = json!(format!("no such index [{index}-not]"));
    assert_eq!(
        (status, &error["reason"]),
        (StatusCode::NOT_FOUND, &missing)
    );
    let nothing = format!("/{index}-not/{request}?ignore_unavailable=true");
    let answer = ok(method, &nothing, None).await;
    assert_eq!(answer[shown], json!({}), "{answer}");
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn an_upgrade_changes_no_index_that_is_read_only() {
    let index = index("kept").await;
    let settings = format!("/{index}/_settings");
    ok(
        "PUT",
        &settings,
        Some(r#"{"index.blocks.read_only": true}"#),
    )
    .await;

    let (status, error) = refused("POST", &format!("/{index}/_upgrade"), None).await;
    let reason = format!("index [{index}] blocked by: [FORBIDDEN/5/index read-only (api)];");
    assert_eq!(
        (status, &error["reason"]),
        (StatusCode::FORBIDDEN, &json!(reason))
    );
    ok("GET", &format!("/{index}/_upgrade"), None).await;
    ok(
        "PUT",
        &settings,
        Some(r#"{"index.blocks.read_only": null}"#),
    )
    .await;
    delete_index_quietly(&index).await;
}

/// Opens a point in time on `indices`.
async fn open(indices: &str) -> String {
    let path = format!("/{indices}/_search/point_in_time?keep_alive=5m");
    let answer = ok("POST", &path, None).await;
    answer["pit_id"].as_str().unwrap_or_default().to_owned()
}

const COLUMNS: &str =
    "format=json&h=index,shard,prirep,segment,generation,docs.count,docs.deleted,size.memory";

/// The rows of `ids` that are about `index`.
async fn rows(ids: &Value, index: &str) -> Vec<Value> {
    let body = json!({"pit_id": ids}).to_string();
    let path = format!("/_cat/pit_segments?{COLUMNS}");
    let answer = ok("GET", &path, Some(&body)).await;
    of_index(&answer, index)
}

fn of_index(answer: &Value, index: &str) -> Vec<Value> {
    let rows = answer.as_array().into_iter().flatten();
    let of_index = rows.filter(|row| row["index"] == index);
    of_index.cloned().collect()
}

fn row(index: &str, generation: u32) -> Value {
    json!({
        "index": index, "shard": "0", "prirep": "p", "segment": format!("_{generation}"),
        "generation": generation.to_string(), "docs.count": "1", "docs.deleted": "0", "size.memory": "0",
    })
}

/// An index of one shard without copies and one document.
async fn small(name: &str) -> String {
    let index = unique_name(name);
    let settings = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}});
    put_index(&index, Some(&settings)).await;
    write(&index).await;
    index
}

#[tokio::test]
async fn a_point_in_time_holds_the_segments_it_was_opened_on() {
    let index = small("held").await;
    let first = open(&index).await;
    write(&index).await;
    let second = open(&index).await;

    let of_first = vec![row(&index, 0)];
    assert_eq!(rows(&json!([first]), &index).await, of_first);
    assert_eq!(rows(&json!(first), &index).await, of_first);
    assert_eq!(rows(&json!([first, first]), &index).await, of_first);
    let of_second = vec![row(&index, 0), row(&index, 1)];
    assert_eq!(rows(&json!([second]), &index).await, of_second);
    assert_eq!(rows(&json!([first, second]), &index).await.len(), 3);
    for (path, body) in [
        ("/_cat/pit_segments/_all", None),
        ("/_cat/pit_segments", Some(r#"{"pit_id":["_all"]}"#)),
    ] {
        let every = ok("GET", &format!("{path}?{COLUMNS}"), body).await;
        assert_eq!(of_index(&every, &index).len(), 3, "{every}");
    }
    let freed = json!({"pit_id": [first]}).to_string();
    ok("DELETE", "/_search/point_in_time", Some(&freed)).await;
    assert_eq!(rows(&json!([first, second]), &index).await, of_second);
    ok("POST", &format!("/{index}/_close"), None).await;
    assert_eq!(rows(&json!([second]), &index).await, Vec::<Value>::new());
    delete_index_quietly(&index).await;
    assert_eq!(rows(&json!([second]), &index).await, Vec::<Value>::new());
}

#[rstest]
#[case::nothing(None, "Validation Failed: 1: no pit ids specified;")]
#[case::empty(Some("{}"), "Validation Failed: 1: no pit ids specified;")]
#[case::none(
    Some(r#"{"pit_id":[]}"#),
    "Validation Failed: 1: no pit ids specified;"
)]
#[case::no_id(Some(r#"{"pit_id":["x"]}"#), "invalid id: [x]")]
#[case::a_number(Some(r#"{"pit_id":1}"#), "invalid id: [1]")]
#[case::an_object_in_the_list(
    Some(r#"{"pit_id":[{}]}"#),
    "pit_id array element should only contain PIT identifier"
)]
#[case::null(
    Some(r#"{"pit_id":null}"#),
    "pit_id element should only contain PIT identifier"
)]
#[case::another_name(
    Some(r#"{"x":["a"]}"#),
    "Unknown parameter [x] in request body or parameter is of the wrong type[START_ARRAY] "
)]
#[case::a_list(Some("[]"), "Malformed content, must start with an object")]
#[tokio::test]
async fn segments_need_the_id_of_a_point_in_time(#[case] body: Option<&str>, #[case] reason: &str) {
    let (status, error) = refused("GET", "/_cat/pit_segments", body).await;

    assert_eq!(
        (status, &error["reason"]),
        (StatusCode::BAD_REQUEST, &json!(reason))
    );
}

#[rstest]
#[case::help("/_cat/pit_segments/_all?help")]
#[case::list("/_cat/pit_segments?help")]
#[tokio::test]
async fn the_columns_of_the_segments_are_listed(#[case] path: &str) {
    let columns = text(path).await;
    insta::allow_duplicates! {
        insta::assert_snapshot!("pit_segments_help", columns);
    }
}

async fn text(path: &str) -> String {
    let answer = reqwest::get(format!("{}{path}", edgewit_e2e::base_url())).await;
    let text = answer.expect("an answer").text().await.expect("text");
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.join("\n")
}

#[rstest]
#[case("described_flag", "action.destructive_requires_name")]
#[case("described_least", "search.max_buckets")]
#[case("described_fraction", "cluster.routing.weighted.default_weight")]
#[case("described_memory", "indices.breaker.request.limit")]
#[case("described_fixed", "indexing_pressure.memory.limit")]
#[case("described_words", "cluster.routing.allocation.enable")]
#[case(
    "described_attributes",
    "cluster.routing.allocation.awareness.attributes"
)]
#[case(
    "described_several",
    "search.phase_took_enabled,action.auto_create_index,nope.setting"
)]
#[case("described_prefix", "cluster.routing.weighted.*,")]
#[case("described_prefix_of_nothing", "nope.*")]
#[case("described_unknown", "nope")]
#[tokio::test]
async fn a_cluster_setting_is_described(#[case] snapshot: &str, #[case] names: &str) {
    let path = format!("/_cluster/settings/_describe?settings={names}");
    let answer = ok("GET", &path, None).await;

    insta::assert_json_snapshot!(snapshot, answer);
}

const NO_NAME: &str =
    "Validation Failed: 1: settings must contain at least one setting name or prefix;";

#[rstest]
#[case::none("", NO_NAME)]
#[case::empty("?settings=", NO_NAME)]
#[case::blank(
    "?settings=a,,b",
    "Validation Failed: 1: settings must not contain blank names;"
)]
#[case::everything(
    "?settings=*",
    "Validation Failed: 1: settings may use a single trailing wildcard such as cluster.routing.allocation.*; got [*];"
)]
#[case::half_a_word(
    "?settings=search*,a.*.b",
    "Validation Failed: 1: settings may use a single trailing wildcard such as cluster.routing.allocation.*; got [search*];"
)]
#[case::another_parameter(
    "?names=a",
    "request [/_cluster/settings/_describe] contains unrecognized parameter: [names]"
)]
#[tokio::test]
async fn a_description_needs_names_or_prefixes(#[case] query: &str, #[case] reason: &str) {
    let path = format!("/_cluster/settings/_describe{query}");
    let (status, error) = refused("GET", &path, None).await;

    assert_eq!(
        (status, &error["reason"]),
        (StatusCode::BAD_REQUEST, &json!(reason))
    );
}

#[tokio::test]
async fn no_node_has_a_block_cache_to_empty() {
    let answer = ok("POST", "/_blockcache/prune?timeout=5s", None).await;
    let summary = json!({"total_nodes_targeted": 0, "successful_nodes": 0, "failed_nodes": 0});
    let expected = json!({"acknowledged": true, "summary": summary, "nodes": {}});
    assert_eq!(answer, expected);
    let (status, error) = refused("POST", "/_blockcache/prune?nodes=x", None).await;
    let reason = "No warm nodes found matching the specified criteria. BlockCache operations can only target warm nodes.";
    assert_eq!(
        (status, &error["reason"]),
        (StatusCode::BAD_REQUEST, &json!(reason))
    );
}
