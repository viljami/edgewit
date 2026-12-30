use std::time::Duration;

use edgewit_testkit_kafka::{Broker, Compression};
use rstest::rstest;

use super::*;

const SOON: Duration = Duration::from_millis(50);

fn source(broker: &Broker) -> Source {
    Source {
        servers: vec![broker.address()],
        topic: "logs".to_owned(),
        partition: 0,
        client_id: "reader".to_owned(),
        security: Security::default(),
        only_committed: false,
    }
}

fn texts(fetched: &Fetched) -> Vec<(i64, &str)> {
    let texts = fetched.records.iter().map(|record| {
        let value = record.value.as_deref().unwrap_or_default();
        (record.offset, std::str::from_utf8(value).unwrap())
    });
    texts.collect()
}

fn why(error: Result<Consumer, Error>) -> String {
    error.unwrap_err().to_string()
}

#[tokio::test]
async fn reads_from_an_offset_on() {
    let broker = Broker::start();
    broker.topic("logs", 2);
    broker.send("logs", 0, &["a", "b", "c"]);
    broker.send("logs", 1, &["other"]);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();

    let fetched = consumer.fetch(1, SOON).await.unwrap();

    assert_eq!(texts(&fetched), [(1, "b"), (2, "c")]);
    assert_eq!((fetched.next, fetched.end), (3, 3));
    assert!(fetched.records[0].timestamp > 1_700_000_000_000);
    assert_eq!(broker.clients(), ["reader"]);
}

#[tokio::test]
async fn waits_for_messages() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();

    let none = consumer.fetch(0, SOON).await.unwrap();
    let (fetched, ()) = tokio::join!(consumer.fetch(0, Duration::from_secs(60)), async {
        tokio::time::sleep(SOON).await;
        broker.send("logs", 0, &["a"]);
    });

    assert_eq!((none.records.len(), none.next, none.end), (0, 0, 0));
    assert_eq!(texts(&fetched.unwrap()), [(0, "a")]);
}

#[rstest]
#[case::gzip(Compression::Gzip)]
#[case::snappy(Compression::Snappy)]
#[case::lz4(Compression::Lz4)]
#[case::zstd(Compression::Zstd)]
#[tokio::test]
async fn reads_compressed_messages(#[case] compression: Compression) {
    let broker = Broker::start();
    broker.topic("logs", 1);
    broker.send_as("logs", 0, &["a", "b"], compression);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();

    let fetched = consumer.fetch(0, SOON).await.unwrap();

    assert_eq!(texts(&fetched), [(0, "a"), (1, "b")]);
}

#[tokio::test]
async fn passes_the_marks_of_transactions() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    broker.send("logs", 0, &["a"]);
    broker.mark("logs", 0);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();

    let fetched = consumer.fetch(0, SOON).await.unwrap();

    assert_eq!(texts(&fetched), [(0, "a")]);
    assert_eq!(fetched.next, 2);
}

#[tokio::test]
async fn finds_offsets() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    broker.send("logs", 0, &["a", "b"]);
    broker.send("logs", 0, &["c"]);
    broker.remove_before("logs", 0, 2);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();

    assert_eq!(consumer.offset(At::Earliest).await, Ok(2));
    assert_eq!(consumer.offset(At::Latest).await, Ok(3));
    assert_eq!(consumer.offset(At::Time(5)).await, Ok(2));
    assert_eq!(consumer.offset(At::Time(-5)).await, Ok(2));
    // Nothing is that late yet.
    assert_eq!(consumer.offset(At::Time(i64::MAX)).await, Ok(3));
}

#[tokio::test]
async fn finds_the_first_offset() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();

    assert_eq!(consumer.offset(At::Earliest).await, Ok(0));
    broker.send("logs", 0, &["a", "b"]);
    assert_eq!(consumer.offset(At::Time(5)).await, Ok(0));
}

#[tokio::test]
async fn fetches_batches_together() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    broker.send("logs", 0, &["a", "b"]);
    broker.send("logs", 0, &["c"]);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();

    let fetched = consumer.fetch(0, SOON).await.unwrap();

    assert_eq!(texts(&fetched), [(0, "a"), (1, "b"), (2, "c")]);
}

#[rstest]
#[case::deleted(1)]
#[case::not_there_yet(4)]
#[tokio::test]
async fn says_that_an_offset_is_not_there(#[case] offset: i64) {
    let broker = Broker::start();
    broker.topic("logs", 1);
    broker.send("logs", 0, &["a", "b"]);
    broker.send("logs", 0, &["c"]);
    broker.remove_before("logs", 0, 2);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();

    let fetched = consumer.fetch(offset, SOON).await;

    assert_eq!(fetched, Err(Error::OutOfRange));
    assert_eq!(texts(&consumer.fetch(2, SOON).await.unwrap()), [(2, "c")]);
}

#[tokio::test]
async fn tries_every_server() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    let nobody = "127.0.0.1:1".to_owned();

    let mut asked = source(&broker);
    asked.servers.insert(0, nobody.clone());
    Consumer::connect(&asked).await.unwrap();
    asked.servers = vec![nobody];
    let refused = why(Consumer::connect(&asked).await);

    assert!(
        refused.starts_with("cannot connect to 127.0.0.1:1: "),
        "{refused}"
    );
}

#[tokio::test]
async fn says_what_is_missing() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    let asked = source(&broker);

    let partition = Source {
        partition: 1,
        ..asked.clone()
    };
    let topic = Source {
        topic: "other".to_owned(),
        ..asked.clone()
    };
    let servers = Source {
        servers: Vec::new(),
        ..asked.clone()
    };
    let port = Source {
        servers: vec!["kafka".to_owned()],
        ..asked
    };

    assert_eq!(
        why(Consumer::connect(&partition).await),
        "topic [logs] does not have partition [1]"
    );
    assert_eq!(
        why(Consumer::connect(&topic).await),
        "UnknownTopicOrPartition"
    );
    assert_eq!(
        why(Consumer::connect(&servers).await),
        "no bootstrap server is given"
    );
    assert_eq!(
        why(Consumer::connect(&port).await),
        "invalid bootstrap server [kafka]"
    );
}

#[tokio::test]
async fn fails_when_the_connection_ends() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();
    broker.disconnect();

    let error = consumer.fetch(0, SOON).await.unwrap_err().to_string();

    assert!(
        error.starts_with("the connection to the broker failed: "),
        "{error}"
    );
}

#[tokio::test]
async fn gives_up_on_a_silent_broker() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    let mut consumer = Consumer::connect(&source(&broker)).await.unwrap();
    broker.silent(true);

    // The time passes at once.
    tokio::time::pause();
    let refused = consumer.fetch(0, SOON).await.unwrap_err();

    assert_eq!(refused.to_string(), "the broker did not answer in time");
}

#[rstest]
#[case("kafka:9092", ("kafka", 9092))]
#[case("[::1]:9092", ("::1", 9092))]
fn reads_an_address(#[case] server: &str, #[case] expected: (&str, u16)) {
    assert_eq!(address(server), Ok(expected));
}

/// The first transaction and the last but one are given up, and the last is still open.
#[rstest]
#[case::everything(false, &["a", "lost", "kept", "z", "lost too", "open"], 9)]
#[case::only_committed(true, &["a", "kept", "z"], 8)]
#[tokio::test]
async fn reads_only_what_is_committed_when_told(
    #[case] only_committed: bool,
    #[case] expected: &[&str],
    #[case] end: i64,
) {
    let broker = Broker::start();
    broker.topic("logs", 1);
    broker.send("logs", 0, &["a"]);
    broker.begin("logs", 0, &["lost"], 7);
    broker.begin("logs", 0, &["kept"], 8);
    broker.end("logs", 0, 7, false);
    broker.end("logs", 0, 8, true);
    broker.send("logs", 0, &["z"]);
    broker.begin("logs", 0, &["lost too"], 7);
    broker.end("logs", 0, 7, false);
    broker.begin("logs", 0, &["open"], 8);
    let source = Source {
        only_committed,
        ..source(&broker)
    };
    let mut consumer = Consumer::connect(&source).await.unwrap();

    let fetched = consumer.fetch(0, SOON).await.unwrap();

    let found: Vec<&str> = texts(&fetched).into_iter().map(|(_, text)| text).collect();
    assert_eq!(found, expected);
    assert_eq!((fetched.next, fetched.end), (end, end));
    assert_eq!(consumer.offset(At::Latest).await.unwrap(), end);
}

/// The producer whose transaction was given up may go on with one that counts.
#[tokio::test]
async fn a_producer_counts_again_after_a_transaction_that_was_given_up() {
    let broker = Broker::start();
    broker.topic("logs", 1);
    broker.begin("logs", 0, &["lost"], 7);
    broker.end("logs", 0, 7, false);
    broker.begin("logs", 0, &["found"], 7);
    broker.end("logs", 0, 7, true);
    let source = Source {
        only_committed: true,
        ..source(&broker)
    };
    let mut consumer = Consumer::connect(&source).await.unwrap();

    let fetched = consumer.fetch(0, SOON).await.unwrap();

    assert_eq!(texts(&fetched), [(2, "found")]);
}
