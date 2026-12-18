//! The NATS `JetStream` source (ADR 0030): a durable pull consumer with explicit acks. Each message becomes the
//! document `<stream>:<stream sequence>` and is acknowledged once Edgewit acknowledged it; a rejected one is
//! terminated, so it is not delivered again.

use std::time::Duration;

use async_nats::jetstream::{
    self, AckKind, Message,
    consumer::{AckPolicy, PullConsumer, pull},
};
use futures_util::StreamExt;

use crate::{
    backoff::Backoff,
    bulk::Doc,
    config::{self, Batch},
    edgewit::{Edgewit, Settled},
    shutdown::Shutdown,
};

/// How long `JetStream` waits for an ack before it delivers a message again: how soon the messages a killed sidecar
/// held come back. While Edgewit is slow or down, the sidecar tells `JetStream` it is still working on its batch
/// every third of this, so the batch is not delivered a second time meanwhile. A copy would answer 409 anyway.
const ACK_WAIT: Duration = Duration::from_secs(10);

/// Runs until a stop is asked for.
///
/// # Errors
///
/// The NATS URL does not parse.
pub async fn run(
    edgewit: &Edgewit,
    batch: Batch,
    config: &config::Nats,
    shutdown: &Shutdown,
) -> Result<(), String> {
    let client = async_nats::ConnectOptions::new()
        .retry_on_initial_connect()
        .connect(&config.url)
        .await
        .map_err(|err| format!("NATS_URL: {}: {err}", config.url))?;
    let context = jetstream::new(client.clone());
    let Some(consumer) = consumer(&context, batch, config, shutdown).await else {
        return Ok(());
    };
    tracing::info!(stream = %config.stream, consumer = %config.consumer, "reading NATS JetStream");
    let mut backoff = Backoff::default();
    while !shutdown.requested() {
        let messages = match fetch(&consumer, batch).await {
            Ok(messages) => messages,
            Err(reason) => {
                tracing::warn!(%reason, "fetching from NATS failed, will retry");
                shutdown.sleep(backoff.next_delay()).await;
                continue;
            }
        };
        backoff = Backoff::default();
        if !messages.is_empty() {
            deliver(edgewit, &messages, shutdown).await;
        }
    }
    // Acks are published asynchronously; send them before the process exits.
    let _ = client.flush().await;
    Ok(())
}

/// The durable consumer, created when missing. `None` when a stop came first.
async fn consumer(
    context: &jetstream::Context,
    batch: Batch,
    config: &config::Nats,
    shutdown: &Shutdown,
) -> Option<PullConsumer> {
    let wanted = pull::Config {
        durable_name: Some(config.consumer.clone()),
        ack_policy: AckPolicy::Explicit,
        ack_wait: ACK_WAIT,
        filter_subject: config.filter_subject.clone().unwrap_or_default(),
        max_ack_pending: i64::try_from(batch.docs * 2).unwrap_or(i64::MAX),
        ..pull::Config::default()
    };
    let mut backoff = Backoff::default();
    loop {
        let found = match context.get_stream(&config.stream).await {
            Ok(stream) => stream
                .get_or_create_consumer(&config.consumer, wanted.clone())
                .await
                .map_err(|err| err.to_string()),
            Err(err) => Err(err.to_string()),
        };
        match found {
            Ok(consumer) => return Some(consumer),
            Err(reason) => {
                tracing::warn!(stream = %config.stream, %reason, "no JetStream consumer yet, will retry");
                if shutdown.sleep(backoff.next_delay()).await {
                    return None;
                }
            }
        }
    }
}

/// Up to one batch of messages, waiting at most the batch's wait for them.
async fn fetch(consumer: &PullConsumer, batch: Batch) -> Result<Vec<Message>, String> {
    let mut stream = consumer
        .fetch()
        .max_messages(batch.docs)
        .max_bytes(batch.bytes)
        .expires(batch.wait)
        .messages()
        .await
        .map_err(|err| err.to_string())?;
    let mut messages = Vec::new();
    while let Some(message) = stream.next().await {
        messages.push(message.map_err(|err| err.to_string())?);
    }
    Ok(messages)
}

/// Writes `messages` and acknowledges each one Edgewit settled.
async fn deliver(edgewit: &Edgewit, messages: &[Message], shutdown: &Shutdown) {
    let mut docs = Vec::new();
    let mut settled = Vec::new();
    for message in messages {
        let parsed = message
            .info()
            .map_err(|err| err.to_string())
            .and_then(|info| {
                Doc::new(
                    format!("{}:{}", info.stream, info.stream_sequence),
                    &message.payload,
                )
            });
        match parsed {
            Ok(doc) => {
                settled.push(None);
                docs.push(doc);
            }
            Err(reason) => {
                tracing::warn!(subject = %message.subject, %reason, "rejected");
                settled.push(Some(Settled::Rejected(reason)));
            }
        }
    }
    let settling = edgewit.settle(&docs, shutdown);
    tokio::pin!(settling);
    let mut progress = tokio::time::interval(ACK_WAIT / 3);
    progress.tick().await;
    let written = loop {
        tokio::select! {
            written = &mut settling => break written,
            _ = progress.tick() => {
                for message in messages {
                    let _ = message.ack_with(AckKind::Progress).await;
                }
            }
        }
    };
    let mut written = written.into_iter();
    for (message, settled) in messages.iter().zip(settled) {
        let settled = settled
            .or_else(|| written.next())
            .unwrap_or(Settled::Pending);
        let acked = match settled {
            Settled::Delivered => message.ack().await,
            Settled::Rejected(_) => message.ack_with(AckKind::Term).await,
            Settled::Pending => continue,
        };
        if let Err(err) = acked {
            // The message comes again after ACK_WAIT, and its copy answers 409.
            tracing::warn!(subject = %message.subject, %err, "ack failed");
        }
    }
}
