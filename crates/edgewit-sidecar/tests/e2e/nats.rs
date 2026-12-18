//! The NATS `JetStream` sidecar against a real NATS server.

use std::time::Duration;

use async_nats::jetstream::{self, stream};
use tokio::time::sleep;

use crate::{
    docker::{Container, free_port},
    edgewit::Edgewit,
    scenario::every_message_arrives_once,
};

/// The pinned image the test runs; `NATS_IMAGE` overrides it.
const IMAGE: &str = "nats:2.12-alpine";

#[tokio::test]
async fn every_nats_message_arrives_once_across_restarts() {
    let index = "sidecar-nats";
    let port = free_port();
    let image = std::env::var("NATS_IMAGE").unwrap_or_else(|_| IMAGE.to_owned());
    let _nats = Container::run(
        "nats",
        &[
            image,
            "-js".to_owned(),
            "-a".to_owned(),
            "127.0.0.1".to_owned(),
            "-p".to_owned(),
            port.to_string(),
        ],
    )
    .await;
    let url = format!("nats://127.0.0.1:{port}");
    let client = connect(&url).await;
    let context = jetstream::new(client);
    context
        .create_stream(stream::Config {
            name: "EVENTS".to_owned(),
            subjects: vec!["events.>".to_owned()],
            ..stream::Config::default()
        })
        .await
        .unwrap();
    let edgewit = Edgewit::start(index).await;
    let env = [("NATS_URL", url), ("NATS_STREAM", "EVENTS".to_owned())];
    every_message_arrives_once("nats", &edgewit, index, &env, async |messages| {
        for message in messages {
            // Wait for JetStream's ack, so the message is stored before the test goes on.
            context
                .publish("events.test", message.into())
                .await
                .unwrap()
                .await
                .unwrap();
        }
    })
    .await;
}

async fn connect(url: &str) -> async_nats::Client {
    for _ in 0..100 {
        if let Ok(client) = async_nats::connect(url).await {
            return client;
        }
        sleep(Duration::from_millis(100)).await;
    }
    panic!("NATS did not start at {url}");
}
