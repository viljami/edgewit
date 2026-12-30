//! A broker that speaks TLS and lets only its users in, and transactions.

use edgewit_testkit_kafka::{Broker, Certificates, Doors, Users};
use rstest::rstest;
use serde_json::{Value, json};

use crate::setup::{World, document, world};

const JAAS: &str = "index.ingestion_source.param.sasl.jaas.config";

fn login(password: &str) -> String {
    format!(
        "org.apache.kafka.common.security.scram.ScramLoginModule required username=\"ada\" password=\"{password}\";"
    )
}

/// The settings of a sign-in with `password` to a broker with `certificates`.
fn secure(certificates: &Certificates, password: &str) -> Value {
    json!({
        "index.ingestion_source.param.security.protocol": "SASL_SSL",
        "index.ingestion_source.param.sasl.mechanism": "SCRAM-SHA-512",
        JAAS: login(password),
        "index.ingestion_source.param.ssl.truststore.type": "PEM",
        "index.ingestion_source.param.ssl.truststore.certificates": certificates.authority,
    })
}

/// Puts a broker into `world` that has users and TLS.
fn guarded(world: &mut World) -> Certificates {
    let certificates = Certificates::of("127.0.0.1");
    world.broker = Broker::behind(Doors {
        tls: Some(certificates.clone()),
        asks_for_certificates: false,
        users: Some(Users::from([("ada".to_owned(), "changeme".to_owned())])),
    });
    world.broker.topic("t", 1);
    certificates
}

#[rstest]
#[tokio::test]
async fn an_index_signs_in_and_does_not_show_how(#[future(awt)] mut world: World) {
    let certificates = guarded(&mut world);
    world.send(&["a", "b"]);
    world.index("i", secure(&certificates, "changeme")).await;
    world.has("i", 2).await;

    for path in ["/i", "/i/_settings?flat_settings=true", "/_cluster/state"] {
        let shown = world.read(path).await.to_string();
        assert!(shown.contains("SCRAM-SHA-512"), "{path}: {shown}");
        assert!(!shown.contains("changeme"), "{path}: {shown}");
    }
}

#[rstest]
#[tokio::test]
async fn a_password_can_be_put_right(#[future(awt)] mut world: World) {
    let certificates = guarded(&mut world);
    world.send(&["a"]);
    world.index("i", secure(&certificates, "guess")).await;
    world
        .counts("i", "/consumer_stats/total_consumer_error_count", 1)
        .await;
    assert_eq!(world.shards("i").await[0]["poller_state"], "NONE");

    let right = json!({JAAS: login("changeme")});
    let changed = world.put("/i/_settings").json(&right).await;
    changed.assert_status_ok();
    world.has("i", 1).await;
}

#[rstest]
#[tokio::test]
async fn what_a_transaction_gave_up_is_left_out_when_told(#[future(awt)] world: World) {
    let (lost, kept) = (document("lost", 1), document("kept", 1));
    world.broker.begin("t", 0, &[&lost], 7);
    world.broker.begin("t", 0, &[&kept], 8);
    world.broker.end("t", 0, 7, false);
    world.broker.end("t", 0, 8, true);
    let committed = json!({"index.ingestion_source.param.isolation.level": "read_committed"});
    world.index("committed", committed).await;
    world.index("all", json!({})).await;
    world.has("all", 2).await;
    world.has("committed", 1).await;
    let ids = json!({"query": {"ids": {"values": ["kept"]}}});
    let found = world.post("/committed/_search", ids).await;
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
}
