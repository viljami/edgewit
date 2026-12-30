//! What a reader does when something is not as it should be.

use rstest::rstest;
use serde_json::{Value, json};

use crate::setup::{World, document, world};

const FAILED: &str = "/message_processor_stats/total_failed_count";
const ERRORS: &str = "/consumer_stats/total_consumer_error_count";

#[rstest]
#[tokio::test]
async fn bad_messages_are_dropped(#[future(awt)] world: World) {
    let sent = [
        &document("a", 1),
        "x",
        r#"{"_id":"b","_source":{"n":"x"}}"#,
        &document("c", 1),
    ];
    world.broker.send("t", 0, &sent);
    world.index("i", json!({})).await;
    world.has("i", 2).await;
    let stats = world.stats("i").await;
    assert_eq!(
        stats["message_processor_stats"]["total_failures_dropped_count"], 1,
        "{stats}"
    );
    assert_eq!(
        stats["consumer_stats"]["total_poller_message_dropped_count"], 1,
        "{stats}"
    );
}

#[rstest]
#[tokio::test]
async fn a_blocking_index_tries_until_it_is_told_to_drop(#[future(awt)] world: World) {
    let sent = [
        &document("a", 1),
        r#"{"_id":"b","_source":{"n":"x"}}"#,
        &document("c", 1),
    ];
    world.broker.send("t", 0, &sent);
    world
        .index(
            "i",
            json!({"index.ingestion_source.error_strategy": "block"}),
        )
        .await;
    world.counts("i", FAILED, 2).await;
    assert_eq!(world.count("i").await, 1);
    let state = world.shards("i").await;
    assert_eq!(state[0]["error_policy"], "BLOCK");
    assert_eq!(state[0]["poller_state"], "PROCESSING");
    let stats = world.stats("i").await;
    assert_eq!(stats["consumer_stats"]["pointer_based_lag"], 2, "{stats}");
    let drop = json!({"index.ingestion_source.error_strategy": "drop"});
    world
        .put("/i/_settings")
        .json(&drop)
        .await
        .assert_status_ok();
    world.has("i", 2).await;
}

#[rstest]
#[tokio::test]
async fn a_blocking_index_stops_at_what_it_cannot_read(#[future(awt)] world: World) {
    world
        .broker
        .send("t", 0, &[&document("a", 1), "x", &document("c", 1)]);
    world
        .index(
            "i",
            json!({"index.ingestion_source.error_strategy": "block"}),
        )
        .await;
    world.is_at("i", "poller_paused", true).await;
    world.is_at("i", "poller_state", "PAUSED").await;
    assert_eq!(world.count("i").await, 1);
    let on = json!({"reset_settings": [{"shard": 0, "mode": "offset", "value": "2"}]});
    let resumed = world.post("/i/ingestion/_resume", on).await;
    assert_eq!(resumed["shards_acknowledged"], true, "{resumed}");
    world.has("i", 2).await;
    world.is_at("i", "poller_paused", false).await;
}

#[rstest]
#[tokio::test]
async fn a_lost_connection_is_made_again(#[future(awt)] world: World) {
    world.send(&["a"]);
    world.index("i", json!({})).await;
    world.has("i", 1).await;
    world.broker.disconnect();
    world.counts("i", ERRORS, 1).await;
    world.send(&["b"]);
    world.has("i", 2).await;
}

#[rstest]
#[tokio::test]
async fn a_new_place_is_not_forgotten_when_the_source_is_lost(#[future(awt)] world: World) {
    world.send(&["a", "b"]);
    world.index("i", json!({})).await;
    world.has("i", 2).await;
    world.post("/i/ingestion/_pause", json!({})).await;
    world.is_at("i", "poller_state", "PAUSED").await;
    world.broker.disconnect();
    let reset = json!({"reset_settings": [{"shard": 0, "mode": "timestamp", "value": "0"}]});
    world.post("/i/ingestion/_resume", reset).await;
    world.counts("i", ERRORS, 1).await;
    let processed = "/message_processor_stats/total_processed_count";
    world.counts("i", processed, 4).await;
}

#[rstest]
#[tokio::test]
async fn a_missing_topic_is_looked_for_again(#[future(awt)] world: World) {
    let other = json!({"index.ingestion_source.param.topic": "later"});
    world.index("i", other).await;
    world.counts("i", ERRORS, 1).await;
    let state = world.shards("i").await;
    assert_eq!(state[0]["poller_state"], "NONE");
    assert_eq!(state[0]["batch_start_pointer"], "");
    let reset = json!({"reset_settings": [{"shard": 0, "mode": "offset", "value": "0"}]});
    let refused = world.post("/i/ingestion/_resume", reset).await;
    let error = refused["failures"]["i"][0]["error"].as_str().unwrap();
    assert!(
        error.contains("nested: IllegalStateException[Consumer is not yet initialized]"),
        "{error}"
    );
    world.broker.topic("later", 1);
    world.broker.send("later", 0, &[&document("a", 1)]);
    // It looks at once when it is told anything.
    world.post("/i/ingestion/_resume", json!({})).await;
    world.has("i", 1).await;
}

#[rstest]
#[tokio::test]
async fn a_start_that_is_no_number_is_a_failure_of_the_source(#[future(awt)] world: World) {
    let bad = json!({
        "index.ingestion_source.pointer.init.reset": "reset_by_offset",
        "index.ingestion_source.pointer.init.reset.value": "x",
    });
    world.index("i", bad).await;
    world.counts("i", ERRORS, 1).await;
    assert_eq!(world.shards("i").await[0]["poller_state"], "NONE");
}

/// An index that starts where its topic has no message any more.
async fn before_the_start(world: &World, settings: Value) {
    for id in ["a", "b", "c"] {
        world.send(&[id]);
    }
    world.broker.remove_before("t", 0, 1);
    let mut all = json!({
        "index.ingestion_source.pointer.init.reset": "reset_by_offset",
        "index.ingestion_source.pointer.init.reset.value": "0",
    });
    all.as_object_mut()
        .unwrap()
        .extend(settings.as_object().unwrap().clone());
    world.index("i", all).await;
}

#[rstest]
#[tokio::test]
async fn a_reader_stops_where_there_are_no_messages(#[future(awt)] world: World) {
    before_the_start(&world, json!({})).await;
    world.is_at("i", "poller_paused", true).await;
    world.is_at("i", "poller_state", "PAUSED").await;
    assert_eq!(world.count("i").await, 0);
}

#[rstest]
#[case::earliest("earliest", 3)]
#[case::latest("Latest", 1)]
#[tokio::test]
async fn a_reader_goes_where_the_source_says(
    #[future(awt)] world: World,
    #[case] reset: &str,
    #[case] count: u64,
) {
    let reset = json!({"index.ingestion_source.param.auto.offset.reset": reset});
    before_the_start(&world, reset).await;
    world
        .counts("i", "/consumer_stats/pointer_based_lag", 0)
        .await;
    world.send(&["d"]);
    world.has("i", count).await;
}

#[rstest]
#[case::of_the_index("/i/_settings", json!({"index.blocks.write": true}), json!({"index.blocks.write": false}))]
#[case::of_the_cluster(
    "/_cluster/settings",
    json!({"persistent": {"cluster.blocks.read_only": true}}),
    json!({"persistent": {"cluster.blocks.read_only": null}}),
)]
#[tokio::test]
async fn a_block_on_writes_halts_the_reader(
    #[future(awt)] world: World,
    #[case] path: &str,
    #[case] on: Value,
    #[case] off: Value,
) {
    world.send(&["a"]);
    world.index("i", json!({})).await;
    world.has("i", 1).await;
    world.put(path).json(&on).await.assert_status_ok();
    world.is_at("i", "poller_state", "PAUSED").await;
    world.is_at("i", "write_block_enabled", true).await;
    world.is_at("i", "poller_paused", false).await;
    world.send(&["b"]);
    world.put(path).json(&off).await.assert_status_ok();
    world.has("i", 2).await;
    world.is_at("i", "write_block_enabled", false).await;
}
