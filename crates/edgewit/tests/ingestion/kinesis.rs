//! Indices that read a stream of Amazon Kinesis (ADR 0493).

mod fake;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use edgewit_core::ingestion::Next;
use rstest::{fixture, rstest};
use serde_json::{Value, json};

use self::fake::{Kinesis, name, number};
use crate::setup::{World, document, world};

const RESET: &str = "index.ingestion_source.pointer.init.reset";
const RESET_VALUE: &str = "index.ingestion_source.pointer.init.reset.value";
const SECRET_KEY: &str = "index.ingestion_source.param.secret_key";
const ERRORS: &str = "/consumer_stats/total_consumer_error_count";

/// A stream of one shard.
#[fixture]
async fn kinesis() -> Kinesis {
    Kinesis::start(1).await
}

fn documents(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| document(id, 1)).collect()
}

/// The settings of `kinesis` with `more`.
fn with(kinesis: &Kinesis, more: Value) -> Value {
    let mut settings = kinesis.settings();
    let Value::Object(more) = more else {
        unreachable!()
    };
    settings.as_object_mut().unwrap().extend(more);
    settings
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

fn pointer(place: usize) -> String {
    let number = number(&name(0), place);
    format!("SequenceNumber{{sequenceNumber={number}}}")
}

/// The ids of the documents of `index`, in their order.
async fn ids(world: &World, index: &str) -> Vec<String> {
    world.post(&format!("/{index}/_refresh"), json!({})).await;
    let found = world.read(&format!("/{index}/_search?size=100")).await;
    let hits = found["hits"]["hits"].as_array().unwrap().iter();
    let mut ids: Vec<String> = hits
        .map(|hit| hit["_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

#[rstest]
#[tokio::test]
async fn an_index_reads_a_stream_and_says_where_it_is(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
) {
    kinesis.send(0, 1000, &documents(&["a", "b"]));
    world.reader("i", kinesis.settings()).await;
    world.has("i", 2).await;
    world.is_at("i", "batch_start_pointer", pointer(1)).await;

    let stats = world.stats("i").await;
    assert_eq!(stats["consumer_stats"]["total_polled_count"], 2);
    assert_eq!(stats["consumer_stats"]["pointer_based_lag"], 0);
    assert_eq!(stats["consumer_stats"]["lag_in_millis"], 0);

    kinesis.send(0, 2000, &documents(&["c"]));
    world.has("i", 3).await;
    assert_eq!(kinesis.asked(), ["TRIM_HORIZON"]);
}

#[rstest]
#[tokio::test]
async fn the_secret_is_not_shown(#[future(awt)] world: World, #[future(awt)] kinesis: Kinesis) {
    world.reader("i", kinesis.settings()).await;
    for path in ["/i", "/i/_settings?flat_settings=true", "/_cluster/state"] {
        let shown = world.read(path).await.to_string();
        assert!(shown.contains("AKIDEXAMPLE"), "{path}: {shown}");
        assert!(!shown.contains(fake::SECRET), "{path}: {shown}");
    }
}

#[rstest]
#[tokio::test]
async fn a_secret_can_be_put_right(#[future(awt)] world: World, #[future(awt)] kinesis: Kinesis) {
    kinesis.send(0, 1000, &documents(&["a"]));
    let wrong = with(&kinesis, json!({SECRET_KEY: "guess"}));
    world.reader("i", wrong).await;
    world.counts("i", ERRORS, 1).await;
    assert_eq!(world.shards("i").await[0]["poller_state"], "NONE");

    let right = json!({SECRET_KEY: fake::SECRET});
    let changed = world.put("/i/_settings").json(&right).await;
    changed.assert_status_ok();
    world.has("i", 1).await;
}

#[rstest]
#[tokio::test]
async fn a_node_that_starts_again_reads_on(
    #[future(awt)] mut world: World,
    #[future(awt)] kinesis: Kinesis,
) {
    kinesis.send(0, 1000, &documents(&["a", "b"]));
    world.reader("i", kinesis.settings()).await;
    world.has("i", 2).await;
    world.post("/i/ingestion/_pause", json!({})).await;
    let kept = Next::After(number(&name(0), 1));
    world.keeps("i", &kept).await;
    world.restart().await;
    kinesis.send(0, 2000, &documents(&["c"]));
    world.post("/i/ingestion/_resume", json!({})).await;

    world.has("i", 3).await;
    assert_eq!(kinesis.asked(), ["TRIM_HORIZON", "AFTER_SEQUENCE_NUMBER"]);
}

#[rstest]
#[case::number(json!({RESET: "reset_by_offset", RESET_VALUE: number(&name(0), 1)}), &["b", "c"])]
#[case::time(json!({RESET: "reset_by_timestamp", RESET_VALUE: "2000"}), &["b", "c"])]
#[case::between(json!({RESET: "reset_by_timestamp", RESET_VALUE: "2001"}), &["c"])]
#[tokio::test]
async fn an_index_starts_where_it_is_told(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
    #[case] start: Value,
    #[case] expected: &[&str],
) {
    for (at, id) in [(1000, "a"), (2000, "b"), (3000, "c")] {
        kinesis.send(0, at, &documents(&[id]));
    }
    world.reader("i", with(&kinesis, start)).await;
    world.is_at("i", "batch_start_pointer", pointer(2)).await;
    assert_eq!(ids(&world, "i").await, expected);
}

#[rstest]
#[case::latest(json!({RESET: "latest"}))]
#[case::time_to_come(json!({RESET: "reset_by_timestamp", RESET_VALUE: "99999999999999"}))]
#[tokio::test]
async fn an_index_can_start_with_what_comes_next(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
    #[case] start: Value,
) {
    kinesis.send(0, 1000, &documents(&["old"]));
    world.reader("i", with(&kinesis, start)).await;
    let nowhere = "SequenceNumber{sequenceNumber=non-existing-sequence-number}";
    world.is_at("i", "batch_start_pointer", nowhere).await;
    kinesis.send(0, now() + 1000, &documents(&["new"]));
    world.has("i", 1).await;
    assert_eq!(ids(&world, "i").await, ["new"]);
}

#[rstest]
#[tokio::test]
async fn an_index_goes_on_from_a_record(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
) {
    let messages = [1, 2, 3].map(|n| json!({"n": n}).to_string());
    kinesis.send(0, 1000, &messages);
    let raw = json!({"index.ingestion_source.mapper_type": "raw_payload"});
    world.reader("i", with(&kinesis, raw)).await;
    world.has("i", 3).await;
    let expected = [0, 1, 2].map(|place| format!("0-{}", number(&name(0), place)));
    assert_eq!(ids(&world, "i").await, expected);

    world.post("/i/ingestion/_pause", json!({})).await;
    let reset =
        |value: &str| json!({"reset_settings": [{"shard": 0, "mode": "offset", "value": value}]});
    let refused = world.post("/i/ingestion/_resume", reset("first")).await;
    let refused = refused.to_string();
    assert!(refused.contains("NumberFormatException"), "{refused}");

    let told = world
        .post("/i/ingestion/_resume", reset(&number(&name(0), 1)))
        .await;
    assert_eq!(told["shards_acknowledged"], true, "{told}");
    world
        .counts("i", "/consumer_stats/total_polled_count", 5)
        .await;
}

#[rstest]
#[tokio::test]
async fn a_long_shard_comes_in_parts(#[future(awt)] world: World, #[future(awt)] kinesis: Kinesis) {
    kinesis.answers_with(2);
    kinesis.send(0, 1000, &documents(&["a", "b", "c", "d", "e"]));
    // While there is more, the reader does not wait.
    let slow = json!({"index.ingestion_source.poll.timeout": "60000"});
    world.reader("i", with(&kinesis, slow)).await;
    world.has("i", 5).await;
}

#[rstest]
#[tokio::test]
async fn refusals_that_pass_are_no_errors(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
) {
    kinesis.send(0, 1000, &documents(&["a"]));
    world.reader("i", kinesis.settings()).await;
    world.has("i", 1).await;
    kinesis.refuse("ProvisionedThroughputExceededException");
    kinesis.expire();
    kinesis.send(0, 2000, &documents(&["b"]));
    world.has("i", 2).await;

    assert!(kinesis.has_refused());
    assert_eq!(world.stats("i").await.pointer(ERRORS), Some(&json!(0)));
    assert_eq!(kinesis.asked(), ["TRIM_HORIZON", "AFTER_SEQUENCE_NUMBER"]);
}

#[rstest]
#[tokio::test]
async fn an_index_that_has_to_wait_shows_that_it_is_late(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
) {
    kinesis.answers_with(1);
    kinesis.is_busy_after(1);
    kinesis.send(0, 1000, &documents(&["a", "b"]));
    world.reader("i", kinesis.settings()).await;
    world.has("i", 1).await;
    while kinesis.requests() < 4 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    world
        .counts("i", "/consumer_stats/lag_in_millis", 1_000_000)
        .await;
}

#[rstest]
#[tokio::test]
async fn an_index_that_has_all_waits_before_it_asks_again(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
) {
    kinesis.send(0, 1000, &documents(&["a"]));
    let slow = json!({"index.ingestion_source.poll.timeout": "60000"});
    world.reader("i", with(&kinesis, slow)).await;
    world.has("i", 1).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(kinesis.requests(), 1);
}

#[rstest]
#[tokio::test]
async fn other_refusals_are_counted_and_tried_again(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
) {
    kinesis.refuse("InternalFailure");
    kinesis.send(0, 1000, &documents(&["a"]));
    world.reader("i", kinesis.settings()).await;
    world.has("i", 1).await;
    assert_eq!(world.stats("i").await.pointer(ERRORS), Some(&json!(1)));
}

#[tokio::test]
async fn shards_keep_their_parts_when_the_stream_is_split() {
    let mut world = world().await;
    let kinesis = Kinesis::start(3).await;
    for (shard, id) in ["a", "b", "c"].into_iter().enumerate() {
        kinesis.send(shard, 1000, &documents(&[id]));
    }
    kinesis.close(0);
    kinesis.send(3, 1000, &documents(&["d"]));
    let shards = json!({"index.number_of_shards": 4});
    world.reader("i", with(&kinesis, shards)).await;
    world.has("i", 4).await;
    let first = world.shards("i").await[0].clone();
    assert_eq!(first["poller_state"], "POLLING", "{first}");

    world.post("/i/ingestion/_pause", json!({})).await;
    world.keeps("i", &Next::After(number(&name(0), 0))).await;
    world.restart().await;
    kinesis.forget();
    // The second shard is the first one that Kinesis names now.
    kinesis.send(0, 2000, &documents(&["e"]));
    world.post("/i/ingestion/_resume", json!({})).await;
    world.has("i", 5).await;
    let found = world.read("/i/_search?q=_id:e&preference=_shards:1").await;
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
}

#[rstest]
#[tokio::test]
async fn a_shard_that_the_stream_does_not_have_waits_for_it(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
) {
    kinesis.send(0, 1000, &documents(&["a"]));
    let shards = json!({"index.number_of_shards": 2});
    world.reader("i", with(&kinesis, shards)).await;
    world.has("i", 1).await;
    kinesis.close(0);
    kinesis.send(1, 2000, &documents(&["b"]));
    world.has("i", 2).await;
}

#[rstest]
#[case::region("region")]
#[case::stream("stream")]
#[case::access_key("access_key")]
#[case::secret_key("secret_key")]
#[tokio::test]
async fn an_index_that_does_not_say_enough_reads_nothing(
    #[future(awt)] world: World,
    #[future(awt)] kinesis: Kinesis,
    #[case] missing: &str,
) {
    let mut settings = kinesis.settings();
    let missing = format!("index.ingestion_source.param.{missing}");
    settings.as_object_mut().unwrap().remove(&missing);
    world.reader("i", settings).await;
    world.counts("i", ERRORS, 1).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(world.shards("i").await[0]["poller_state"], "NONE");
}
