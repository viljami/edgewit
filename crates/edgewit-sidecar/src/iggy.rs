//! The Apache Iggy source (ADR 0030): a consumer whose offsets the Iggy server keeps, polling every partition of a
//! topic over TCP. Each message becomes the document `<stream>:<topic>:<partition>:<offset>`; the consumer's position
//! moves past a message only once Edgewit settled it and every message before it.

use iggy::prelude::{
    AutoLogin, Client, Consumer, ConsumerOffsetClient, Credentials, Identifier, IggyClient,
    MessageClient, PollOptions, PolledMessages, PollingStrategy, TopicClient,
};

use crate::{
    backoff::Backoff,
    bulk::Doc,
    config::{self, Batch},
    edgewit::{Edgewit, Settled},
    shutdown::Shutdown,
};

/// Runs until a stop is asked for.
///
/// # Errors
///
/// A stream, topic or consumer name Iggy refuses, or a client that cannot be built.
pub async fn run(
    edgewit: &Edgewit,
    batch: Batch,
    config: &config::Iggy,
    shutdown: &Shutdown,
) -> Result<(), String> {
    let name = |value: &str, what: &str| {
        Identifier::named(value).map_err(|err| format!("{what}: {value}: {err}"))
    };
    let stream = name(&config.stream, "IGGY_STREAM")?;
    let topic = name(&config.topic, "IGGY_TOPIC")?;
    let consumer = Consumer::new(name(&config.consumer, "IGGY_CONSUMER")?);
    let client = IggyClient::builder()
        .with_tcp()
        .with_server_address(config.address.clone())
        .with_auto_sign_in(AutoLogin::Enabled(Credentials::UsernamePassword(
            config.username.clone(),
            config.password.clone().into(),
        )))
        .with_reconnection_max_retries(None)
        .build()
        .map_err(|err| format!("IGGY_ADDRESS: {}: {err}", config.address))?;
    let Some(partitions) = connect(&client, config, &stream, &topic, shutdown).await else {
        return Ok(());
    };
    tracing::info!(stream = %config.stream, topic = %config.topic, ?partitions, "reading Apache Iggy");
    let source = Source {
        client: &client,
        stream: &stream,
        topic: &topic,
        consumer: &consumer,
        config,
    };
    let options = PollOptions {
        count: u32::try_from(batch.docs).unwrap_or(u32::MAX),
        max_bytes: u32::try_from(batch.bytes).unwrap_or(u32::MAX),
        ..PollOptions::default()
    };
    let mut backoff = Backoff::default();
    while !shutdown.requested() {
        let mut idle = true;
        for &partition in &partitions {
            if shutdown.requested() {
                break;
            }
            let strategy = PollingStrategy::next();
            match client
                .poll_messages(&stream, &topic, partition, &consumer, &strategy, options)
                .await
            {
                Ok(polled) if polled.messages.is_empty() => {}
                Ok(polled) => {
                    idle = false;
                    backoff = Backoff::default();
                    source.deliver(edgewit, partition, &polled, shutdown).await;
                }
                Err(err) => {
                    tracing::warn!(partition, %err, "polling Iggy failed, will retry");
                    shutdown.sleep(backoff.next_delay()).await;
                }
            }
        }
        if idle {
            shutdown.sleep(batch.wait).await;
        }
    }
    let _ = client.disconnect().await;
    Ok(())
}

/// Connects and reads the topic's partitions, retrying until it exists. `None` when a stop came first.
async fn connect(
    client: &IggyClient,
    config: &config::Iggy,
    stream: &Identifier,
    topic: &Identifier,
    shutdown: &Shutdown,
) -> Option<Vec<u32>> {
    let mut backoff = Backoff::default();
    loop {
        let found = async {
            // Signs in too (auto sign-in), also after every reconnect.
            client.connect().await.map_err(|err| err.to_string())?;
            let details = client
                .get_topic(stream, topic)
                .await
                .map_err(|err| err.to_string())?;
            details
                .map(|details| details.partitions.iter().map(|p| p.id).collect::<Vec<_>>())
                .ok_or_else(|| "the topic does not exist".to_owned())
        };
        match found.await {
            Ok(partitions) => return Some(partitions),
            Err(reason) => {
                tracing::warn!(address = %config.address, %reason, "Iggy is not ready, will retry");
                if shutdown.sleep(backoff.next_delay()).await {
                    return None;
                }
            }
        }
    }
}

struct Source<'a> {
    client: &'a IggyClient,
    stream: &'a Identifier,
    topic: &'a Identifier,
    consumer: &'a Consumer,
    config: &'a config::Iggy,
}

impl Source<'_> {
    /// Writes one poll's messages and moves the consumer past the settled ones at the start of it.
    async fn deliver(
        &self,
        edgewit: &Edgewit,
        partition: u32,
        polled: &PolledMessages,
        shutdown: &Shutdown,
    ) {
        let mut docs = Vec::new();
        let mut settled = Vec::new();
        for message in &polled.messages {
            let id = format!(
                "{}:{}:{partition}:{}",
                self.config.stream, self.config.topic, message.header.offset
            );
            match Doc::new(id, &message.payload) {
                Ok(doc) => {
                    settled.push(None);
                    docs.push(doc);
                }
                Err(reason) => {
                    tracing::warn!(partition, offset = message.header.offset, %reason, "rejected");
                    settled.push(Some(Settled::Rejected(reason)));
                }
            }
        }
        let mut written = edgewit.settle(&docs, shutdown).await.into_iter();
        let settled: Vec<Settled> = settled
            .into_iter()
            .map(|settled| {
                settled
                    .or_else(|| written.next())
                    .unwrap_or(Settled::Pending)
            })
            .collect();
        let Some(last) = settled
            .iter()
            .take_while(|s| s.is_settled())
            .count()
            .checked_sub(1)
        else {
            return;
        };
        let Some(checkpoint) = polled.checkpoint_at(last) else {
            return;
        };
        if let Err(err) = self
            .client
            .store_consumer_position(self.consumer, self.stream, self.topic, &checkpoint)
            .await
        {
            // The next poll reads these messages again, and their copies answer 409.
            tracing::warn!(partition, %err, "storing the consumer offset failed");
        }
    }
}
