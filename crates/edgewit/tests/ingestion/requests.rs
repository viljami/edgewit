//! The requests on indices that read a stream: `_pause`, `_resume`, `_state`, and those that OpenSearch refuses. The
//! expected answers are those of OpenSearch 3.10.1.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::setup::{World, world};

/// An entry of `_state` for a shard of an index whose reader stands at `offset`.
fn at(offset: i64, state: &str) -> Value {
    json!({
        "shard": 0,
        "poller_state": state,
        "error_policy": "DROP",
        "poller_paused": state == "PAUSED",
        "write_block_enabled": false,
        "batch_start_pointer": format!("KafkaOffset{{offset={offset}}}"),
        "is_primary": true,
        "node": "edgewit",
    })
}

#[rstest]
#[tokio::test]
async fn an_index_pauses_and_resumes(#[future(awt)] world: World) {
    world.send(&["a", "b"]);
    world.index("i", json!({})).await;
    world.has("i", 2).await;
    let told = world.post("/i/ingestion/_pause", json!({})).await;
    assert_eq!(
        told,
        json!({"acknowledged": true, "shards_acknowledged": true})
    );
    world.is_at("i", "poller_state", "PAUSED").await;
    world.send(&["c"]);
    assert_eq!(world.shards("i").await, json!([at(1, "PAUSED")]));
    let metadata = world.read("/_cluster/state/metadata/i").await;
    let status = &metadata["metadata"]["indices"]["i"]["ingestion_status"];
    assert_eq!(*status, json!({"is_paused": true}));
    assert_eq!(world.count("i").await, 2);
    let told = world.post("/i/ingestion/_resume", json!({})).await;
    assert_eq!(
        told,
        json!({"acknowledged": true, "shards_acknowledged": true})
    );
    world.has("i", 3).await;
    world
        .is_at("i", "batch_start_pointer", "KafkaOffset{offset=2}")
        .await;
    assert_eq!(world.shards("i").await, json!([at(2, "POLLING")]));
}

#[rstest]
#[case::offset("offset", "1", 2)]
#[case::time("timestamp", "0", 3)]
#[tokio::test]
async fn an_index_goes_on_from_where_it_is_told(
    #[future(awt)] world: World,
    #[case] mode: &str,
    #[case] value: &str,
    #[case] again: i64,
) {
    const PROCESSED: &str = "/message_processor_stats/total_processed_count";
    world.send(&["a", "b", "c"]);
    world.index("i", json!({})).await;
    world.has("i", 3).await;
    let reset = json!({"reset_settings": [{"shard": 0, "mode": mode, "value": value}]});
    let refused = world.post("/i/ingestion/_resume", reset.clone()).await;
    let error = "BroadcastShardOperationFailedException[operation indices:admin/ingestion/updateState failed]; \
                 nested: IllegalStateException[Cannot reset consumer when poller is not paused]; ";
    assert_eq!(
        refused,
        json!({
            "acknowledged": true,
            "shards_acknowledged": false,
            "failures": {"i": [{"shard": 0, "error": error}]},
        })
    );
    world.post("/i/ingestion/_pause", json!({})).await;
    world.post("/i/ingestion/_resume", reset).await;
    world.counts("i", PROCESSED, 3 + again).await;
    assert_eq!(
        world.stats("i").await.pointer(PROCESSED),
        Some(&json!(3 + again))
    );
}

#[rstest]
#[tokio::test]
async fn a_reset_to_no_number_leaves_the_index_paused(#[future(awt)] world: World) {
    world.index("i", json!({})).await;
    world.kept("i", 0).await;
    world.post("/i/ingestion/_pause", json!({})).await;
    let reset = json!({"reset_settings": [{"shard": 0, "mode": "offset", "value": "q"}]});
    let refused = world.post("/i/ingestion/_resume", reset).await;
    assert_eq!(
        refused["failures"]["i"][0]["error"],
        "BroadcastShardOperationFailedException[operation indices:admin/ingestion/updateState failed]; nested: \
         OpenSearchException[Failed to reset stream poller]; nested: NumberFormatException[For input string: \"q\"]; "
    );
    world.is_at("i", "poller_paused", true).await;
    // A shard that is not there is told nothing.
    let other = json!({"reset_settings": [{"shard": 9, "mode": "offset", "value": "q"}]});
    let resumed = world.post("/i/ingestion/_resume", other).await;
    assert_eq!(resumed["shards_acknowledged"], true, "{resumed}");
    world.is_at("i", "poller_paused", false).await;
}

#[rstest]
#[tokio::test]
async fn an_index_that_reads_no_stream_has_no_state(#[future(awt)] world: World) {
    const WHY: &str =
        "Unable to retrieve ingestion state as the shard does not have ingestion enabled.";
    world.put("/plain").await.assert_status_ok();
    world.index("i", json!({})).await;
    let error = format!(
        "BroadcastShardOperationFailedException[operation indices:admin/ingestion/updateState failed]; nested: \
         OpenSearchException[{WHY}]; "
    );
    let failures = json!({"plain": [{"shard": 0, "error": error}]});
    let told = world.post("/plain,i/ingestion/_pause", json!({})).await;
    assert_eq!(told["failures"], failures);
    assert_eq!(told["shards_acknowledged"], false);
    world.is_at("i", "poller_paused", true).await;
    let state = world.read("/plain,i/ingestion/_state").await;
    let failure = json!({
        "shard": 0,
        "index": "plain",
        "status": "INTERNAL_SERVER_ERROR",
        "reason": {"type": "exception", "reason": WHY},
    });
    assert_eq!(
        state["_shards"],
        json!({"total": 2, "successful": 1, "failed": 1, "failures": [failure]})
    );
    assert_eq!(state["ingestion_state"].as_object().unwrap().len(), 1);
    // A wildcard asks for those that have one.
    let state = world.read("/*/ingestion/_state").await;
    assert_eq!(
        state["_shards"],
        json!({"total": 1, "successful": 1, "failed": 0})
    );
    let stats = world.stats("plain").await;
    assert_eq!(stats, Value::Null);
}

#[rstest]
#[tokio::test]
async fn a_closed_index_cannot_be_told(#[future(awt)] world: World) {
    world.index("i", json!({})).await;
    world.post("/i/_close", json!({})).await;
    let told = world.post("/i/ingestion/_pause", json!({})).await;
    assert_eq!(told["shards_acknowledged"], false, "{told}");
    let refused = world.get("/i/ingestion/_state").await;
    refused.assert_status_bad_request();
    assert_eq!(
        refused.json::<Value>()["error"]["type"],
        "index_closed_exception"
    );
    let left_out = world
        .read("/i/ingestion/_state?ignore_unavailable=true")
        .await;
    assert_eq!(left_out["ingestion_state"], json!({}));
}

#[rstest]
#[tokio::test]
async fn a_wildcard_for_nothing_tells_nobody(#[future(awt)] world: World) {
    let told = world.post("/x*/ingestion/_pause", json!({})).await;
    assert_eq!(
        told,
        json!({"acknowledged": true, "shards_acknowledged": false})
    );
}

#[rstest]
#[tokio::test]
async fn states_come_in_pages(#[future(awt)] world: World) {
    world.broker.topic("t", 3);
    world.index("i", json!({"index.number_of_shards": 3})).await;
    world.index("j", json!({})).await;
    let mut path = "/i,j/ingestion/_state?size=2".to_owned();
    let mut pages = Vec::new();
    loop {
        let page = world.read(&path).await;
        let indices = page["ingestion_state"].as_object().unwrap().iter();
        let shards = indices.flat_map(|(name, shards)| {
            let shards = shards.as_array().unwrap().iter();
            shards.map(move |shard| format!("{name}{}", shard["shard"]))
        });
        pages.push(shards.collect::<Vec<_>>());
        let Some(next) = page["next_page_token"].as_str() else {
            break;
        };
        path = format!("/i,j/ingestion/_state?size=2&next_token={next}");
    }
    assert_eq!(pages, [vec!["i0", "i1"], vec!["i2", "j0"]]);
    let some = world
        .read("/i,j/ingestion/_state?shards=0,2,9&size=3")
        .await;
    let shards = some["ingestion_state"]["i"].as_array().unwrap().iter();
    let shards: Vec<&Value> = shards.map(|shard| &shard["shard"]).collect();
    assert_eq!(shards, [0, 2]);
    assert_eq!(some["_shards"]["total"], 3);
    let all = world.read("/i/ingestion/_state?shards=_all").await;
    assert_eq!(all["_shards"]["total"], 3);
}

#[rstest]
#[case::shard("shards=a", "number_format_exception", "For input string: \"a\"")]
#[case::no_size(
    "size=0",
    "illegal_argument_exception",
    "size must be greater than zero"
)]
#[case::size(
    "size=abc",
    "illegal_argument_exception",
    "Failed to parse int parameter [size] with value [abc]"
)]
#[case::order(
    "sort=x",
    "illegal_argument_exception",
    "value of sort can either be asc or desc"
)]
#[case::token(
    "next_token=x",
    "parse_exception",
    "Parameter [next_token] has been tainted and is incorrect. Please provide a valid [next_token]."
)]
#[case::timeout(
    "timeout=abc",
    "illegal_argument_exception",
    "failed to parse setting [timeout] with value [abc] as a time value: unit is missing or unrecognized"
)]
#[case::unknown(
    "bogus=1",
    "illegal_argument_exception",
    "request [/i/ingestion/_state] contains unrecognized parameter: [bogus]"
)]
#[tokio::test]
async fn bad_parameters_of_state(
    #[future(awt)] world: World,
    #[case] query: &str,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    world.index("i", json!({})).await;
    let refused = world.get(&format!("/i/ingestion/_state?{query}")).await;
    refused.assert_status_bad_request();
    let error = &refused.json::<Value>()["error"];
    assert_eq!(
        (error["type"].as_str(), error["reason"].as_str()),
        (Some(kind), Some(reason))
    );
}

#[rstest]
#[tokio::test]
async fn an_index_named_twice_is_refused(#[future(awt)] world: World) {
    world.index("i", json!({})).await;
    let refused = world.get("/i,i/ingestion/_state").await;
    refused.assert_status_bad_request();
    let error = &refused.json::<Value>()["error"];
    assert_eq!(error["type"], "action_request_validation_exception");
    assert_eq!(
        error["reason"],
        "Validation Failed: 1: duplicate index names provided;"
    );
}

#[rstest]
#[case::state("_state")]
#[case::pause("_pause")]
#[case::resume("_resume")]
#[tokio::test]
async fn bad_requests(#[future(awt)] world: World, #[case] endpoint: &str) {
    let path = format!("/missing/ingestion/{endpoint}");
    let server = world.server();
    let (right, wrong) = if endpoint == "_state" {
        (server.get(&path), server.post(&path))
    } else {
        (server.post(&path), server.get(&path))
    };
    right.await.assert_status_not_found();
    wrong.await.assert_status(StatusCode::METHOD_NOT_ALLOWED);
    if endpoint == "_state" {
        return;
    }
    for name in ["timeout", "cluster_manager_timeout", "bogus"] {
        let refused = server.post(&format!("{path}?{name}=abc")).await;
        refused.assert_status_bad_request();
    }
}

#[rstest]
#[tokio::test]
async fn resume_reads_its_body(#[future(awt)] world: World) {
    world.index("i", json!({})).await;
    let refused = world.post("/i/ingestion/_resume", json!({"x": 1})).await;
    assert_eq!(refused["error"]["reason"], "Unexpected field: x");
    let server = world.server();
    server.post("/i/ingestion/_resume").await.assert_status_ok();
}

const INDEXING: &str =
    "push-based indexing is not supported in ingestion engine, use streaming source instead";
const DELETION: &str =
    "push-based deletion is not supported in ingestion engine, use streaming source instead";

#[rstest]
#[case::index("PUT", "/i/_doc/a", json!({"n": 1}), INDEXING)]
#[case::create("PUT", "/i/_create/b", json!({"n": 1}), INDEXING)]
#[case::update("POST", "/i/_update/a", json!({"doc": {"n": 1}}), INDEXING)]
#[case::delete("DELETE", "/i/_doc/a", json!({}), DELETION)]
#[case::update_by_query("POST", "/i/_update_by_query?refresh=true", json!({}), INDEXING)]
#[case::delete_by_query("POST", "/i/_delete_by_query?refresh=true", json!({"query": {"match_all": {}}}), DELETION)]
#[tokio::test]
async fn clients_write_nothing(
    #[future(awt)] world: World,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Value,
    #[case] reason: &str,
) {
    world.send(&["a"]);
    world.index("i", json!({})).await;
    world.has("i", 1).await;
    let refused = world
        .method(method.parse().unwrap(), path)
        .json(&body)
        .await;
    refused.assert_status_bad_request();
    let error = &refused.json::<Value>()["error"];
    assert_eq!(error["type"], "ingestion_engine_exception", "{error}");
    assert_eq!(error["reason"], reason);
}

#[rstest]
#[tokio::test]
async fn a_bulk_request_writes_nothing(#[future(awt)] world: World) {
    world.index("i", json!({})).await;
    let lines = "{\"index\":{\"_id\":\"a\"}}\n{\"n\":1}\n{\"create\":{}}\n{\"n\":1}\n\
                 {\"update\":{\"_id\":\"a\"}}\n{\"doc\":{\"n\":1}}\n{\"delete\":{\"_id\":\"a\"}}\n";
    let answer: Value = world
        .server()
        .post("/i/_bulk")
        .text(lines)
        .content_type("application/x-ndjson")
        .await
        .json();
    let items = answer["items"].as_array().unwrap().iter();
    let errors: Vec<(&Value, &str)> = items
        .map(|item| {
            let (_, item) = item.as_object().unwrap().iter().next().unwrap();
            (&item["status"], item["error"]["reason"].as_str().unwrap())
        })
        .collect();
    let status = json!(400);
    let expected = [INDEXING, INDEXING, INDEXING, DELETION].map(|reason| (&status, reason));
    assert_eq!(errors, expected);
}

#[rstest]
#[tokio::test]
async fn a_reindex_writes_nothing(#[future(awt)] world: World) {
    world.index("i", json!({})).await;
    world
        .put("/plain/_doc/a?refresh=true")
        .json(&json!({"n": 1}))
        .await;
    let body = json!({"source": {"index": "plain"}, "dest": {"index": "i"}});
    let answer = world.post("/_reindex", body).await;
    assert_eq!(
        answer["failures"][0]["cause"]["reason"], INDEXING,
        "{answer}"
    );
}

#[rstest]
#[tokio::test]
async fn a_clone_reads_no_stream(#[future(awt)] world: World) {
    world.send(&["a"]);
    world.index("i", json!({})).await;
    world.has("i", 1).await;
    world
        .put("/i/_settings")
        .json(&json!({"index.blocks.write": true}))
        .await
        .assert_status_ok();
    let body = json!({"settings": {"index.blocks.write": null}});
    world
        .put("/i/_clone/copy")
        .json(&body)
        .await
        .assert_status_ok();
    assert_eq!(world.count("copy").await, 1);
    let settings = world.read("/copy/_settings").await;
    let settings = &settings["copy"]["settings"]["index"];
    assert_eq!(settings["ingestion_source"], Value::Null, "{settings}");
    world
        .put("/copy/_doc/b")
        .json(&json!({"n": 1}))
        .await
        .assert_status(StatusCode::CREATED);
}

#[rstest]
#[tokio::test]
async fn an_index_that_cannot_be_read_is_not_made(#[future(awt)] world: World) {
    let body = json!({"settings": {"index.ingestion_source.type": "kafka"}});
    let refused = world.put("/i").json(&body).await;
    refused.assert_status_bad_request();
    world.get("/i").await.assert_status_not_found();
}
