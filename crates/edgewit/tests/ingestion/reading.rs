//! What comes out of a topic, and from where on.

use rstest::rstest;
use serde_json::{Value, json};

use crate::setup::{World, document, world};

#[rstest]
#[tokio::test]
async fn documents_come_in_as_they_are_sent(#[future(awt)] world: World) {
    world.send(&["a", "b"]);
    world.index("i", json!({})).await;
    world.has("i", 2).await;
    world.broker.send(
        "t",
        0,
        &[&document("a", 7), r#"{"_id":"b","_op_type":"delete"}"#],
    );
    world.has("i", 1).await;
    let found = world.read("/i/_doc/a").await;
    assert_eq!(found["_source"], json!({"n": 7}));
    assert_eq!(world.broker.clients(), ["edgewit-i-0"]);
}

#[rstest]
#[tokio::test]
async fn each_shard_reads_the_partition_with_its_number(#[future(awt)] world: World) {
    world.broker.topic("t", 3);
    for partition in 0..3 {
        let ids = ["a", "b", "c"].map(|id| format!("{id}{partition}"));
        let sent = ids[..=partition].iter().map(|id| document(id, 1));
        let sent: Vec<String> = sent.collect();
        let sent: Vec<&str> = sent.iter().map(String::as_str).collect();
        world.broker.send("t", partition, &sent);
    }
    world.index("i", json!({"index.number_of_shards": 3})).await;
    world.has("i", 6).await;
    let shards = world.shards("i").await;
    let pointers = shards.as_array().unwrap().iter();
    let pointers: Vec<Value> = pointers
        .map(|shard| shard["batch_start_pointer"].clone())
        .collect();
    let expected = [0, 1, 2].map(|offset| format!("KafkaOffset{{offset={offset}}}"));
    assert_eq!(pointers, expected);
    let stats = world.read("/i/_stats/docs?level=shards").await;
    let counts = ["0", "1", "2"]
        .map(|shard| stats["indices"]["i"]["shards"][shard][0]["docs"]["count"].clone());
    assert_eq!(counts, [1, 2, 3]);
}

#[rstest]
#[case::earliest(json!({"index.ingestion_source.pointer.init.reset": "earliest"}), 4)]
#[case::latest(json!({"index.ingestion_source.pointer.init.reset": "latest"}), 1)]
#[case::offset(json!({
    "index.ingestion_source.pointer.init.reset": "reset_by_offset",
    "index.ingestion_source.pointer.init.reset.value": "2",
}), 2)]
#[case::time_to_come(json!({
    "index.ingestion_source.pointer.init.reset": "reset_by_timestamp",
    "index.ingestion_source.pointer.init.reset.value": "99999999999999",
}), 1)]
#[tokio::test]
async fn an_index_starts_where_it_is_told(
    #[future(awt)] world: World,
    #[case] settings: Value,
    #[case] count: u64,
) {
    world.send(&["a", "b", "c"]);
    world.index("i", settings).await;
    world
        .counts("i", "/consumer_stats/pointer_based_lag", 0)
        .await;
    world.send(&["d"]);
    world.has("i", count).await;
}

#[rstest]
#[tokio::test]
async fn more_than_a_batch_comes_in_order(#[future(awt)] world: World) {
    let sent: Vec<String> = (0..25).map(|n| document("a", n)).collect();
    let sent: Vec<&str> = sent.iter().map(String::as_str).collect();
    world.broker.send("t", 0, &sent);
    world.broker.mark("t", 0);
    let few = json!({"index.ingestion_source.poll.max_batch_size": "10"});
    world.index("i", few).await;
    world
        .counts("i", "/message_processor_stats/total_processed_count", 25)
        .await;
    assert_eq!(world.read("/i/_doc/a").await["_source"], json!({"n": 24}));
    // The mark at the end is no message to wait for.
    world.is_at("i", "poller_state", "POLLING").await;
    let stats = world.stats("i").await;
    assert_eq!(stats["consumer_stats"]["pointer_based_lag"], 0, "{stats}");
    assert_eq!(stats["consumer_stats"]["lag_in_millis"], 0, "{stats}");
    assert_eq!(stats["consumer_stats"]["total_polled_count"], 25, "{stats}");
}

#[rstest]
#[tokio::test]
async fn a_node_that_starts_again_reads_on(#[future(awt)] mut world: World) {
    world.send(&["a", "b"]);
    world.index("i", json!({})).await;
    world.has("i", 2).await;
    // To pause it has it keep where it is.
    world.post("/i/ingestion/_pause", json!({})).await;
    world.is_at("i", "poller_state", "PAUSED").await;
    world.kept("i", 2).await;
    world.restart().await;
    world.send(&["c"]);
    world.is_at("i", "poller_state", "PAUSED").await;
    world.is_at("i", "poller_paused", true).await;
    assert_eq!(world.count("i").await, 2);
    world.post("/i/ingestion/_resume", json!({})).await;
    world.has("i", 3).await;
    let stats = world.stats("i").await;
    assert_eq!(
        stats["message_processor_stats"]["total_processed_count"], 1,
        "{stats}"
    );
}

#[rstest]
#[tokio::test]
async fn an_index_that_found_nothing_yet_keeps_where_it_started(#[future(awt)] mut world: World) {
    world.send(&["a"]);
    let latest = json!({"index.ingestion_source.pointer.init.reset": "latest"});
    world.index("i", latest).await;
    world.kept("i", 1).await;
    world.restart().await;
    world.send(&["b"]);
    world.has("i", 1).await;
}

#[rstest]
#[tokio::test]
async fn a_closed_index_reads_on_when_it_is_opened(#[future(awt)] world: World) {
    world.send(&["a"]);
    world.index("i", json!({})).await;
    world.has("i", 1).await;
    world.post("/i/_close", json!({})).await;
    world.kept("i", 1).await;
    world.send(&["b"]);
    world.post("/i/_open", json!({})).await;
    world.has("i", 2).await;
}

#[rstest]
#[tokio::test]
async fn an_index_made_again_starts_anew(#[future(awt)] world: World) {
    world.send(&["a"]);
    world.index("i", json!({})).await;
    world.has("i", 1).await;
    world.delete("/i").await.assert_status_ok();
    world.index("i", json!({})).await;
    world.has("i", 1).await;
}

#[rstest]
#[tokio::test]
async fn an_index_goes_over_to_another_topic(#[future(awt)] world: World) {
    world.send(&["a"]);
    world.index("i", json!({})).await;
    world.has("i", 1).await;
    world.broker.topic("other", 1);
    world.broker.send("other", 0, &["x", &document("b", 1)]);
    let changed = json!({"index.ingestion_source.param.topic": "other"});
    world
        .put("/i/_settings")
        .json(&changed)
        .await
        .assert_status_ok();
    world.has("i", 2).await;
}

#[rstest]
#[tokio::test]
async fn the_final_pipeline_runs_and_no_other(#[future(awt)] world: World) {
    for (id, field) in [("one", "first"), ("two", "last")] {
        let pipeline = json!({"processors": [{"set": {"field": field, "value": true}}]});
        let put = world
            .put(&format!("/_ingest/pipeline/{id}"))
            .json(&pipeline);
        put.await.assert_status_ok();
    }
    world.send(&["a"]);
    let pipelines = json!({"index.default_pipeline": "one", "index.final_pipeline": "two"});
    world.index("i", pipelines).await;
    world.has("i", 1).await;
    let found = world.read("/i/_doc/a").await;
    assert_eq!(found["_source"], json!({"n": 1, "last": true}));
    let stats = world.stats("i").await;
    assert_eq!(stats["pipeline_stats"]["total_execution_count"], 1);
}
