//! Index blocks: the `index.blocks.*` settings and `PUT /{index}/_block/{block}`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/blocks/>
//!
//! `index.blocks.metadata` is tested on Edgewit alone (`crates/edgewit/tests/index_blocks.rs`): while one index has it,
//! every request that lists all indices is refused, which would fail the tests that run at the same time.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const WRITE: &str = "[FORBIDDEN/8/index write (api)]";
const READ: &str = "[FORBIDDEN/7/index read (api)]";
const READ_ONLY: &str = "[FORBIDDEN/5/index read-only (api)]";
const DOCUMENT: &str = r#"{"n": 1}"#;

/// An index with document `1`, its alias `{index}-al`, and `block` on.
async fn blocked(block: &str) -> String {
    let name = unique_name("index-blocks");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "integer"}}},
        "aliases": {format!("{name}-al"): {}},
    });
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    let written = call(
        "PUT",
        &format!("/{name}/_doc/1?refresh=true"),
        Some(DOCUMENT),
    )
    .await;
    assert_eq!(written.0, 201, "{}", written.1);
    set(&name, block, "true").await;
    name
}

async fn set(name: &str, block: &str, value: &str) {
    let body = format!(r#"{{"index.blocks.{block}": {value}}}"#);
    ok("PUT", &format!("/{name}/_settings"), Some(&body)).await;
}

/// Takes the block that keeps an index from being deleted off, and deletes it.
async fn clean(name: &str) {
    set(name, "read_only", "null").await;
    delete_index_quietly(name).await;
}

#[rstest]
#[case::index("write", "PUT", "/{}/_doc/2", DOCUMENT, WRITE)]
#[case::create("write", "PUT", "/{}/_create/2", DOCUMENT, WRITE)]
#[case::update("write", "POST", "/{}/_update/1", r#"{"doc": {"n": 2}}"#, WRITE)]
#[case::delete("write", "DELETE", "/{}/_doc/1", "", WRITE)]
#[case::through_an_alias("write", "PUT", "/{}-al/_doc/2", DOCUMENT, WRITE)]
#[case::get("read", "GET", "/{}/_doc/1", "", READ)]
#[case::search("read", "GET", "/{}/_search", "", READ)]
#[case::search_by_pattern("read", "GET", "/{}*/_search?ignore_unavailable=true", "", READ)]
#[case::count("read", "GET", "/{}/_count", "", READ)]
#[case::explain("read", "GET", "/{}/_explain/1?q=n:1", "", READ)]
#[case::analyze("read", "GET", "/{}/_analyze", r#"{"text": "a"}"#, READ)]
#[case::scroll("read", "GET", "/{}/_search?scroll=1m", "", READ)]
#[case::point_in_time("read", "POST", "/{}/_search/point_in_time?keep_alive=1m", "", READ)]
#[case::delete_by_query(
    "read",
    "POST",
    "/{}/_delete_by_query",
    r#"{"query": {"term": {"n": 1}}}"#,
    READ
)]
#[case::update_by_query("read", "POST", "/{}/_update_by_query", "", READ)]
#[case::read_only_write("read_only", "PUT", "/{}/_doc/2", DOCUMENT, READ_ONLY)]
#[case::read_only_delete("read_only", "DELETE", "/{}/_doc/1", "", READ_ONLY)]
#[case::read_only_force_merge("read_only", "POST", "/{}/_forcemerge", "", READ_ONLY)]
#[case::read_only_mapping(
    "read_only",
    "PUT",
    "/{}/_mapping",
    r#"{"properties": {"q": {"type": "keyword"}}}"#,
    READ_ONLY
)]
#[case::read_only_settings(
    "read_only",
    "PUT",
    "/{}/_settings",
    r#"{"index.number_of_replicas": 0}"#,
    READ_ONLY
)]
#[case::read_only_two_settings(
    "read_only",
    "PUT",
    "/{}/_settings",
    r#"{"index.blocks.read_only": false, "index.blocks.write": true}"#,
    READ_ONLY
)]
#[case::read_only_other_block(
    "read_only",
    "PUT",
    "/{}/_settings",
    r#"{"index.blocks.write": true}"#,
    READ_ONLY
)]
#[case::read_only_alias("read_only", "PUT", "/{}/_alias/other", "", READ_ONLY)]
#[case::read_only_alias_removal("read_only", "DELETE", "/{}/_alias/{}-al", "", READ_ONLY)]
#[case::read_only_alias_actions(
    "read_only",
    "POST",
    "/_aliases",
    r#"{"actions": [{"remove_index": {"index": "{}"}}]}"#,
    READ_ONLY
)]
#[case::read_only_close("read_only", "POST", "/{}/_close", "", READ_ONLY)]
#[case::read_only_open("read_only", "POST", "/{}/_open", "", READ_ONLY)]
#[case::read_only_block_api("read_only", "PUT", "/{}/_block/write", "", READ_ONLY)]
#[case::read_only_index("read_only", "DELETE", "/{}", "", READ_ONLY)]
#[case::read_only_index_by_pattern("read_only", "DELETE", "/{}*", "", READ_ONLY)]
#[tokio::test]
async fn a_block_refuses(
    #[case] block: &str,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: &str,
    #[case] reason: &str,
) {
    let name = blocked(block).await;
    let body = body.replace("{}", &name);
    let body = (!body.is_empty()).then_some(body.as_str());
    let answer = refused(method, &path.replace("{}", &name), body).await;
    clean(&name).await;
    let reason = format!("index [{name}] blocked by: {reason};");
    assert_eq!(
        answer,
        (403, "cluster_block_exception".to_owned(), reason),
        "{block}"
    );
}

#[rstest]
#[case::write_search("write", "GET", "/{}/_search", "")]
#[case::write_mapping(
    "write",
    "PUT",
    "/{}/_mapping",
    r#"{"properties": {"q": {"type": "keyword"}}}"#
)]
#[case::write_settings("write", "PUT", "/{}/_settings", r#"{"index.number_of_replicas": 0}"#)]
#[case::write_force_merge("write", "POST", "/{}/_forcemerge", "")]
#[case::write_alias("write", "PUT", "/{}/_alias/{}-other", "")]
#[case::write_close("write", "POST", "/{}/_close", "")]
#[case::write_delete("write", "DELETE", "/{}", "")]
#[case::write_deletes_nothing(
    "write",
    "POST",
    "/{}/_delete_by_query",
    r#"{"query": {"term": {"n": 9}}}"#
)]
#[case::read_write("read", "PUT", "/{}/_doc/1", DOCUMENT)]
#[case::read_update("read", "POST", "/{}/_update/1", r#"{"doc": {"n": 2}}"#)]
#[case::read_document_delete("read", "DELETE", "/{}/_doc/1", "")]
#[case::read_validate("read", "GET", "/{}/_validate/query", "")]
#[case::read_field_caps("read", "GET", "/{}/_field_caps?fields=*", "")]
#[case::read_stats("read", "GET", "/{}/_stats", "")]
#[case::read_refresh("read", "POST", "/{}/_refresh", "")]
#[case::read_only_search("read_only", "GET", "/{}/_search", "")]
#[case::read_only_get("read_only", "GET", "/{}/_doc/1", "")]
#[case::read_only_metadata("read_only", "GET", "/{}", "")]
#[case::read_only_refresh("read_only", "POST", "/{}/_refresh", "")]
#[case::read_only_flush("read_only", "POST", "/{}/_flush", "")]
#[case::read_only_cache("read_only", "POST", "/{}/_cache/clear", "")]
#[case::read_only_lifted(
    "read_only",
    "PUT",
    "/{}/_settings",
    r#"{"index.blocks.read_only": false}"#
)]
#[tokio::test]
async fn a_block_lets_through(
    #[case] block: &str,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: &str,
) {
    let name = blocked(block).await;
    let body = (!body.is_empty()).then_some(body);
    let (status, answer) = call(method, &path.replace("{}", &name), body).await;
    if method != "DELETE" || path != "/{}" {
        clean(&name).await;
    }
    assert_eq!(status, 200, "{answer}");
}

#[rstest]
#[case::update_by_query("/{}/_update_by_query", None)]
#[case::delete_by_query("/{}/_delete_by_query", Some(r#"{"query": {"match_all": {}}}"#))]
#[tokio::test]
async fn a_blocked_write_by_query_changes_nothing(#[case] path: &str, #[case] body: Option<&str>) {
    let name = blocked("write").await;
    let (status, _) = call("POST", &path.replace("{}", &name), body).await;
    let kept = ok("GET", &format!("/{name}/_doc/1"), None).await;
    clean(&name).await;
    assert_eq!(status, 403);
    assert_eq!(kept["_version"], 1);
}

#[tokio::test]
async fn each_bulk_item_has_its_own_block() {
    let (closed, open) = (blocked("write").await, blocked("read").await);
    let lines = [
        json!({"index": {"_index": closed, "_id": "2"}}),
        json!({"n": 2}),
        json!({"delete": {"_index": closed, "_id": "1"}}),
        json!({"index": {"_index": open, "_id": "2"}}),
        json!({"n": 2}),
    ];
    let body: String = lines.iter().map(|line| line.to_string() + "\n").collect();
    let answer = ok("POST", "/_bulk", Some(&body)).await;
    for name in [&closed, &open] {
        clean(name).await;
    }
    let items = &answer["items"];
    for (item, action) in [(&items[0], "index"), (&items[1], "delete")] {
        assert_eq!(item[action]["status"], 403, "{item}");
        assert_eq!(
            item[action]["error"],
            json!({
                "type": "cluster_block_exception",
                "reason": format!("index [{closed}] blocked by: {WRITE};"),
            })
        );
    }
    assert_eq!(items[2]["index"]["status"], 201, "{answer}");
}

#[tokio::test]
async fn multi_requests_answer_for_each_index() {
    let (blocked_, other) = (blocked("read").await, blocked("write").await);
    let docs = json!({"docs": [{"_index": blocked_, "_id": "1"}, {"_index": other, "_id": "1"}]});
    let got = ok("POST", "/_mget", Some(&docs.to_string())).await;
    let searches =
        format!("{{\"index\": \"{blocked_}\"}}\n{{}}\n{{\"index\": \"{other}\"}}\n{{}}\n");
    let found = ok("POST", "/_msearch", Some(&searches)).await;
    for name in [&blocked_, &other] {
        clean(name).await;
    }
    let reason = json!(format!("index [{blocked_}] blocked by: {READ};"));
    assert_eq!(got["docs"][0]["error"]["reason"], reason, "{got}");
    assert_eq!(got["docs"][1]["found"], true, "{got}");
    assert_eq!(found["responses"][0]["status"], 403, "{found}");
    assert_eq!(found["responses"][0]["error"]["reason"], reason, "{found}");
    assert_eq!(
        found["responses"][1]["hits"]["total"]["value"], 1,
        "{found}"
    );
}

#[tokio::test]
async fn a_search_opened_before_the_block_goes_on() {
    let name = blocked("write").await;
    let opened = ok(
        "POST",
        &format!("/{name}/_search/point_in_time?keep_alive=1m"),
        None,
    )
    .await;
    set(&name, "read", "true").await;
    let body = json!({"pit": {"id": opened["pit_id"]}}).to_string();
    let found = ok("POST", "/_search", Some(&body)).await;
    let ids = json!({"pit_id": [opened["pit_id"]]}).to_string();
    ok("DELETE", "/_search/point_in_time", Some(&ids)).await;
    clean(&name).await;
    assert_eq!(found["hits"]["total"]["value"], 1);
}

#[tokio::test]
async fn a_rollover_needs_the_metadata_of_the_write_index() {
    let name = unique_name("index-blocks");
    let first = format!("{name}-000001");
    let alias = json!({"aliases": {name.clone(): {"is_write_index": true}}});
    put_index(&first, Some(&alias)).await;
    set(&first, "read_only", "true").await;
    let refusal = refused("POST", &format!("/{name}/_rollover"), None).await;
    set(&first, "read_only", "null").await;
    set(&first, "write", "true").await;
    let rolled = ok("POST", &format!("/{name}/_rollover"), None).await;
    for index in [first.clone(), format!("{name}-000002")] {
        clean(&index).await;
    }
    assert_eq!(
        refusal.2,
        format!("index [{first}] blocked by: {READ_ONLY};")
    );
    assert_eq!(rolled["rolled_over"], true);
}

#[tokio::test]
async fn the_settings_show_the_blocks_and_their_defaults() {
    let name = blocked("write").await;
    set(&name, "read", "false").await;
    let shown = ok(
        "GET",
        &format!("/{name}/_settings/index.blocks.*?include_defaults=true&flat_settings=true"),
        None,
    )
    .await;
    let state = ok("GET", &format!("/_cluster/state/blocks/{name}"), None).await;
    clean(&name).await;
    assert_eq!(
        shown[&name]["settings"],
        json!({"index.blocks.read": "false", "index.blocks.write": "true"})
    );
    for block in ["metadata", "read_only", "read_only_allow_delete"] {
        let setting = format!("index.blocks.{block}");
        assert_eq!(shown[&name]["defaults"][setting], "false", "{shown}");
    }
    assert_eq!(
        state["blocks"]["indices"][&name],
        json!({"8": {"description": "index write (api)", "retryable": false, "levels": ["write"]}})
    );
}

#[tokio::test]
async fn a_block_can_be_set_at_creation_and_must_be_a_boolean() {
    let name = unique_name("index-blocks");
    let body = |value: &str| json!({"settings": {"blocks": {"read_only": value}}});
    let refusal = put_index(&name, Some(&body("maybe"))).await;
    assert_eq!(refusal.status(), 400);
    let refusal: Value = refusal.json().await.expect("JSON");
    put_index(&name, Some(&body("true"))).await;
    let written = refused("PUT", &format!("/{name}/_doc/1"), Some(DOCUMENT)).await;
    clean(&name).await;
    assert_eq!(
        refusal["error"]["reason"],
        "Failed to parse value [maybe] as only [true] or [false] are allowed."
    );
    assert_eq!(
        written.2,
        format!("index [{name}] blocked by: {READ_ONLY};")
    );
}

#[rstest]
#[case::write("write")]
#[case::read("read")]
#[case::read_only("read_only")]
#[tokio::test]
async fn the_block_api_adds_a_block(#[case] block: &str) {
    let name = unique_name("index-blocks");
    put_index(&name, None).await;
    let path = format!("/{name}/_block/{block}?timeout=10s&cluster_manager_timeout=10s");
    let first = ok("PUT", &path, None).await;
    let state = ok("GET", &format!("/_cluster/state/blocks/{name}"), None).await;
    let body = format!(r#"{{"index.blocks.{block}": null}}"#);
    let again = match block {
        "write" | "read" => Some(ok("PUT", &path, None).await),
        _ => None,
    };
    ok("PUT", &format!("/{name}/_settings"), Some(&body)).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        first,
        json!({
            "acknowledged": true,
            "shards_acknowledged": true,
            "indices": [{"name": name, "blocked": true}],
        })
    );
    let blocks = state["blocks"]["indices"][&name].as_object();
    assert_eq!(blocks.map(serde_json::Map::len), Some(1), "{state}");
    if let Some(again) = again {
        assert_eq!(
            again,
            json!({"acknowledged": true, "shards_acknowledged": false, "indices": []})
        );
    }
}

#[rstest]
#[case::unknown(
    "/{}/_block/nope",
    400,
    "illegal_argument_exception",
    "No block found with name nope"
)]
#[case::flood_stage(
    "/{}/_block/read_only_allow_delete",
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: read_only_allow_delete block is for internal use only;"
)]
#[case::no_index(
    "/{}-missing/_block/write",
    404,
    "index_not_found_exception",
    "no such index [{}-missing]"
)]
#[tokio::test]
async fn the_block_api_refuses(
    #[case] path: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let name = unique_name("index-blocks");
    put_index(&name, None).await;
    let answer = refused("PUT", &path.replace("{}", &name), None).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        answer,
        (status, kind.to_owned(), reason.replace("{}", &name))
    );
}
