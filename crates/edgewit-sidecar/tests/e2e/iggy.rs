//! The Apache Iggy sidecar against a real Iggy server.

use std::{str::FromStr, time::Duration};

use iggy::prelude::{
    AutoLogin, Client, Credentials, Identifier, IggyClient, IggyMessage, MessageClient,
    Partitioning, StreamClient, StreamCreateOptions, TopicClient, TopicCreateOptions,
};
use tokio::time::sleep;

use crate::{
    docker::{Container, free_port},
    edgewit::Edgewit,
    scenario::every_message_arrives_once,
};

/// The pinned server image the test runs, the release the sidecar's SDK (0.12.0) belongs to; `IGGY_IMAGE` overrides
/// it.
const IMAGE: &str = "apache/iggy:0.10.0";
/// An obviously fake root password for the throwaway server.
const PASSWORD: &str = "changeme";

#[tokio::test]
async fn every_iggy_message_arrives_once_across_restarts() {
    let index = "sidecar-iggy";
    let port = free_port();
    let image = std::env::var("IGGY_IMAGE").unwrap_or_else(|_| IMAGE.to_owned());
    let mut args: Vec<String> = Vec::new();
    // Iggy's io_uring runtime needs the syscalls Docker's default seccomp profile blocks.
    args.extend(["--security-opt".to_owned(), "seccomp=unconfined".to_owned()]);
    for env in [
        "IGGY_ROOT_USERNAME=iggy".to_owned(),
        format!("IGGY_ROOT_PASSWORD={PASSWORD}"),
        format!("IGGY_TCP_ADDRESS=127.0.0.1:{port}"),
        "IGGY_HTTP_ENABLED=false".to_owned(),
        "IGGY_QUIC_ENABLED=false".to_owned(),
        "IGGY_WEBSOCKET_ENABLED=false".to_owned(),
        "IGGY_MEMORY_POOL_ENABLED=false".to_owned(),
    ] {
        args.extend(["-e".to_owned(), env]);
    }
    args.push(image);
    let _iggy = Container::run("iggy", &args).await;
    let address = format!("127.0.0.1:{port}");
    let client = connect(&address).await;
    let stream = Identifier::named("events").unwrap();
    let topic = Identifier::named("logs").unwrap();
    client
        .create_stream("events", &StreamCreateOptions::default())
        .await
        .unwrap();
    client
        .create_topic(
            &stream,
            "logs",
            &TopicCreateOptions {
                partitions_count: Some(3),
                ..TopicCreateOptions::default()
            },
        )
        .await
        .unwrap();
    let edgewit = Edgewit::start(index).await;
    let env = [
        ("IGGY_ADDRESS", address),
        ("IGGY_PASSWORD", PASSWORD.to_owned()),
        ("IGGY_STREAM", "events".to_owned()),
        ("IGGY_TOPIC", "logs".to_owned()),
    ];
    every_message_arrives_once("iggy", &edgewit, index, &env, async |messages| {
        for chunk in messages.chunks(100) {
            let mut chunk: Vec<IggyMessage> = chunk
                .iter()
                .map(|message| {
                    IggyMessage::from_str(std::str::from_utf8(message).unwrap()).unwrap()
                })
                .collect();
            client
                .send_messages(&stream, &topic, &Partitioning::balanced(), &mut chunk)
                .await
                .unwrap();
        }
    })
    .await;
}

async fn connect(address: &str) -> IggyClient {
    let client = IggyClient::builder()
        .with_tcp()
        .with_server_address(address.to_owned())
        .with_auto_sign_in(AutoLogin::Enabled(Credentials::UsernamePassword(
            "iggy".to_owned(),
            PASSWORD.to_owned().into(),
        )))
        .build()
        .unwrap();
    for _ in 0..100 {
        if client.connect().await.is_ok() {
            return client;
        }
        sleep(Duration::from_millis(100)).await;
    }
    panic!("Iggy did not start at {address}");
}
