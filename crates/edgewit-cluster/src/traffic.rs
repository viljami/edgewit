//! What a node and the others of its cluster say to each other, counted for `_nodes/stats/transport` (ADR 0520): the messages
//! each way with the bytes of their bodies, and the connections that the node opened.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    task::{Context, Poll},
};

use hyper::Uri;
use hyper_util::client::legacy::connect::HttpConnector;
use tower_service::Service;

/// The counts since the node started.
#[derive(Debug, Default)]
pub struct Traffic {
    opened: AtomicU64,
    sent: Messages,
    received: Messages,
}

#[derive(Debug, Default)]
struct Messages {
    count: AtomicU64,
    bytes: AtomicU64,
}

impl Messages {
    fn add(&self, bytes: u64) {
        self.count.fetch_add(1, Relaxed);
        self.bytes.fetch_add(bytes, Relaxed);
    }

    fn get(&self) -> (u64, u64) {
        (self.count.load(Relaxed), self.bytes.load(Relaxed))
    }
}

impl Traffic {
    /// Counts a message of `bytes` that this node sent: a request, or the answer to one.
    pub fn send(&self, bytes: u64) {
        self.sent.add(bytes);
    }

    /// Counts a message of `bytes` that this node received.
    pub fn receive(&self, bytes: u64) {
        self.received.add(bytes);
    }

    /// How many messages this node sent, and their bytes.
    #[must_use]
    pub fn sent(&self) -> (u64, u64) {
        self.sent.get()
    }

    /// How many messages this node received, and their bytes.
    #[must_use]
    pub fn received(&self) -> (u64, u64) {
        self.received.get()
    }

    /// How many connections to other nodes this node opened, or tried to.
    #[must_use]
    pub fn opened(&self) -> u64 {
        self.opened.load(Relaxed)
    }
}

/// A connector that counts what it opens.
#[derive(Debug, Clone)]
pub(crate) struct Connector {
    pub inner: HttpConnector,
    pub traffic: Arc<Traffic>,
}

impl Service<Uri> for Connector {
    type Response = <HttpConnector as Service<Uri>>::Response;
    type Error = <HttpConnector as Service<Uri>>::Error;
    type Future = <HttpConnector as Service<Uri>>::Future;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        self.traffic.opened.fetch_add(1, Relaxed);
        self.inner.call(uri)
    }
}

#[cfg(test)]
mod tests;
