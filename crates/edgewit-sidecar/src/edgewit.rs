//! Sends batches to Edgewit's `_bulk` until every document is delivered or rejected (ADR 0030).

use std::time::Duration;

use base64::{Engine, prelude::BASE64_STANDARD};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, header};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::TokioExecutor,
};

use crate::{
    backoff::Backoff,
    bulk::{self, Answer, Doc, Outcome},
    config::Sink,
    shutdown::Shutdown,
};

/// A request that takes longer is abandoned and sent again; its `create`s make that safe.
const REQUEST_TIMEOUT: Duration = Duration::from_mins(2);

/// What finally became of one document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// Edgewit acknowledged it (now or before): acknowledge the message.
    Delivered,
    /// It can never be written: acknowledge the message without it.
    Rejected(String),
    /// A stop was asked for before it was decided: leave the message unacknowledged.
    Pending,
}

impl Settled {
    /// Whether the message may be acknowledged to its broker.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        !matches!(self, Self::Pending)
    }
}

/// Edgewit's `_bulk`, for one index.
pub struct Edgewit {
    http: Client<HttpConnector, Full<Bytes>>,
    sink: Sink,
}

impl Edgewit {
    #[must_use]
    pub fn new(sink: Sink) -> Self {
        let mut connector = HttpConnector::new();
        connector.set_nodelay(true);
        connector.set_connect_timeout(Some(Duration::from_secs(3)));
        Self {
            http: Client::builder(TokioExecutor::new())
                .pool_idle_timeout(Duration::from_mins(1))
                .build(connector),
            sink,
        }
    }

    /// Writes `docs` and returns what became of each, in order. Retries until each is delivered or rejected, or a
    /// stop is asked for.
    pub async fn settle(&self, docs: &[Doc], shutdown: &Shutdown) -> Vec<Settled> {
        let mut settled = vec![Settled::Pending; docs.len()];
        // Groups of positions in `docs` still to send; a refused request splits its group in two.
        let mut groups = vec![(0..docs.len()).collect::<Vec<_>>()];
        let mut backoff = Backoff::default();
        while let Some(mut group) = groups.pop() {
            while !group.is_empty() {
                if shutdown.requested() {
                    return settled;
                }
                let batch: Vec<&Doc> = group.iter().map(|&at| &docs[at]).collect();
                match self.send(&batch).await {
                    Answer::Items(outcomes) => {
                        let mut again = Vec::new();
                        for (at, outcome) in group.iter().zip(outcomes) {
                            match outcome {
                                Outcome::Delivered => settled[*at] = Settled::Delivered,
                                Outcome::Rejected(reason) => {
                                    tracing::warn!(id = %docs[*at].id, %reason, "rejected");
                                    settled[*at] = Settled::Rejected(reason);
                                }
                                Outcome::Retry(reason) => {
                                    tracing::warn!(id = %docs[*at].id, %reason, "will retry");
                                    again.push(*at);
                                }
                            }
                        }
                        group = again;
                        if group.is_empty() {
                            backoff = Backoff::default();
                        } else if shutdown.sleep(backoff.next_delay()).await {
                            return settled;
                        }
                    }
                    Answer::RetryAll(reason) => {
                        tracing::warn!(documents = group.len(), %reason, "_bulk failed, will retry");
                        if shutdown.sleep(backoff.next_delay()).await {
                            return settled;
                        }
                    }
                    Answer::Split(reason) if group.len() == 1 => {
                        tracing::warn!(id = %docs[group[0]].id, %reason, "rejected");
                        settled[group[0]] = Settled::Rejected(reason);
                        group.clear();
                    }
                    Answer::Split(reason) => {
                        tracing::warn!(documents = group.len(), %reason, "_bulk refused, splitting");
                        let second = group.split_off(group.len() / 2);
                        groups.push(second);
                        groups.push(std::mem::take(&mut group));
                    }
                }
            }
        }
        settled
    }

    /// One `_bulk` request, and what its answer means.
    async fn send(&self, docs: &[&Doc]) -> Answer {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(format!("{}/_bulk", self.sink.url))
            .header(header::CONTENT_TYPE, "application/x-ndjson");
        if let Some(credentials) = &self.sink.credentials {
            let pair = format!("{}:{}", credentials.username, credentials.password);
            let basic = format!("Basic {}", BASE64_STANDARD.encode(pair));
            let mut value = match header::HeaderValue::try_from(basic) {
                Ok(value) => value,
                Err(err) => {
                    return Answer::RetryAll(format!("the credentials are not a header: {err}"));
                }
            };
            value.set_sensitive(true);
            request = request.header(header::AUTHORIZATION, value);
        }
        let body = Full::new(Bytes::from(bulk::body(&self.sink.index, docs)));
        let request = match request.body(body) {
            Ok(request) => request,
            Err(err) => return Answer::RetryAll(err.to_string()),
        };
        let exchange = async {
            let response = self
                .http
                .request(request)
                .await
                .map_err(|err| format!("{}: {err}", self.sink.url))?;
            let status = response.status().as_u16();
            let body = response
                .into_body()
                .collect()
                .await
                .map_err(|err| err.to_string())?
                .to_bytes();
            Ok::<_, String>((status, body))
        };
        match tokio::time::timeout(REQUEST_TIMEOUT, exchange).await {
            Ok(Ok((status, body))) => bulk::answer(status, &body, docs.len()),
            Ok(Err(reason)) => Answer::RetryAll(reason),
            Err(_) => Answer::RetryAll(format!("no answer within {REQUEST_TIMEOUT:?}")),
        }
    }
}

#[cfg(test)]
mod tests;
