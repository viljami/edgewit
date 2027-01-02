//! The scroll that reads a remote index: OpenSearch's own requests, one batch at a time.

use std::time::{Duration, Instant};

use axum::http::Method;
use edgewit_core::{
    error::{ErrorKind, IndexError},
    progress::Progress,
};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};

use super::{FIRST_PAUSE, RETRIES, Request, connection::Connection};
use crate::{cluster_settings::Store, params, sm_jobs::encode};

/// What a request without a query copies.
pub(super) const ALL: &str = r#"{"match_all":{}}"#;

/// How long a pause lasts before it is looked whether the copy was cancelled.
const GLANCE: Duration = Duration::from_secs(1);

/// How often a remote that is busy or away is asked again for the same batch, and the shortest pause before it.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    pub retries: u32,
    pub first: Duration,
}

impl Patience {
    /// What the cluster settings say.
    pub fn of(settings: &Store) -> Self {
        Self {
            retries: settings.value(RETRIES).parse().unwrap_or(15),
            first: params::duration(&settings.value(FIRST_PAUSE))
                .unwrap_or(Duration::from_millis(500)),
        }
    }
}

const NOT_OPENSEARCH: &str =
    "Error parsing the response, remote is likely not an OpenSearch instance";

/// One batch.
#[derive(Debug, Default)]
pub(super) struct Page {
    pub timed_out: bool,
    /// The shards that failed, as a reindex answers them.
    pub failures: Vec<Value>,
    pub total: u64,
    pub hits: Vec<Hit>,
}

/// One document.
#[derive(Debug, Deserialize)]
pub(super) struct Hit {
    #[serde(rename = "_index")]
    pub index: String,
    #[serde(rename = "_id")]
    pub id: String,
    #[serde(rename = "_routing")]
    pub routing: Option<String>,
    #[serde(rename = "_version")]
    pub version: Option<u64>,
    /// The document as the remote keeps it.
    #[serde(rename = "_source")]
    pub source: Option<Box<RawValue>>,
}

/// What a search or a scroll answers.
#[derive(Deserialize)]
struct Answer {
    #[serde(rename = "_scroll_id")]
    scroll_id: Option<String>,
    timed_out: bool,
    #[serde(rename = "_shards")]
    shards: Shards,
    hits: Hits,
}

#[derive(Deserialize)]
struct Shards {
    total: u64,
    successful: u64,
    #[serde(default)]
    failures: Vec<Value>,
}

#[derive(Deserialize)]
struct Hits {
    total: Total,
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
struct Total {
    value: u64,
}

/// The scroll of one copy.
pub(super) struct Scroll<'a> {
    connection: Connection<'a>,
    request: &'a Request,
    pub progress: &'a Progress,
    patience: Patience,
    id: Option<String>,
    /// How often the remote was busy or away and was asked again.
    pub retries: u64,
    /// How many documents it has given out.
    read: u64,
}

impl<'a> Scroll<'a> {
    pub fn new(
        connection: Connection<'a>,
        request: &'a Request,
        progress: &'a Progress,
        patience: Patience,
    ) -> Self {
        Self {
            connection,
            request,
            progress,
            patience,
            id: None,
            retries: 0,
            read: 0,
        }
    }

    /// Checks what the remote is, then opens the scroll.
    ///
    /// # Errors
    ///
    /// A remote that cannot be reached, refuses, or is no cluster this can read.
    pub async fn first(&mut self) -> Result<Page, IndexError> {
        let root = self
            .connection
            .ask(&Method::GET, "/", String::new())
            .await?;
        check_version(&root)?;
        let indices: Vec<String> = self
            .request
            .indices
            .iter()
            .map(|index| encode(index))
            .collect();
        let path = format!(
            "/{}/_search?scroll={}&size={}",
            indices.join(","),
            encode(&self.request.scroll),
            self.request.size,
        );
        let search = &self.request.search;
        let body = json!({
            "query": search.get("query").cloned().unwrap_or_else(|| json!({"match_all": {}})),
            "sort": ["_doc"],
            "_source": search.get("_source").cloned().unwrap_or(Value::Bool(true)),
            "version": true,
        });
        self.page(&path, body.to_string()).await
    }

    /// The batch after the last one.
    ///
    /// # Errors
    ///
    /// As [`Scroll::first`].
    pub async fn next(&mut self) -> Result<Page, IndexError> {
        let path = format!("/_search/scroll?scroll={}", encode(&self.request.scroll));
        let body = json!({"scroll_id": self.id}).to_string();
        self.page(&path, body).await
    }

    /// Lets the remote forget the scroll. A failure only means that it forgets it later, by itself.
    pub async fn close(mut self) {
        if let Some(id) = self.id.take() {
            let body = json!({"scroll_id": [id]}).to_string();
            let closed = self
                .connection
                .ask(&Method::DELETE, "/_search/scroll", body)
                .await;
            if closed.is_err() {
                tracing::debug!("a reindex from a remote left its scroll open");
            }
        }
    }

    async fn page(&mut self, path: &str, body: String) -> Result<Page, IndexError> {
        let answer = self.patiently(path, body).await?;
        let answer: Answer = serde_json::from_slice(&answer).map_err(|_| not_opensearch())?;
        if answer.scroll_id.is_some() {
            self.id = answer.scroll_id;
        }
        self.read += answer.hits.hits.len() as u64;
        let mut failures = failures(&answer.shards);
        if answer.hits.hits.is_empty() {
            failures.extend(self.skipped(answer.hits.total.value));
        }
        Ok(Page {
            timed_out: answer.timed_out,
            failures,
            total: answer.hits.total.value,
            hits: answer.hits.hits,
        })
    }

    /// The failure of a scroll that ended before it gave out `total` documents: a remote that failed after it had read a
    /// batch goes on with the next one when it is asked again. OpenSearch does not notice.
    fn skipped(&self, total: u64) -> Option<Value> {
        (self.retries > 0 && self.read < total).then(|| {
            let read = self.read;
            json!({
                "status": 500,
                "reason": {
                    "type": "runtime_exception",
                    "reason": format!("the remote failed on the way and gave out {read} of {total} documents"),
                },
            })
        })
    }

    /// Sends a search again while the remote is busy, fails or cannot be reached, waiting longer each time as OpenSearch
    /// does: with its settings from half a second to 12 minutes. The first question, what the remote is, is asked once, so
    /// a wrong address is told right away.
    async fn patiently(&mut self, path: &str, body: String) -> Result<Vec<u8>, IndexError> {
        let mut tried = 0;
        loop {
            let answer = self.connection.ask(&Method::POST, path, body.clone()).await;
            let is_last = tried == self.patience.retries || !answer.as_ref().is_err_and(may_pass);
            if is_last || !self.waits(pause(self.patience.first, tried)).await {
                return answer;
            }
            tried += 1;
            self.retries += 1;
        }
    }

    /// Lets `pause` pass, and answers whether the copy still goes on.
    async fn waits(&self, pause: Duration) -> bool {
        let until = Instant::now() + pause;
        while !self.progress.is_cancelled() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            tokio::time::sleep(left.min(GLANCE)).await;
        }
        false
    }
}

/// Whether the same request may do better later.
fn may_pass(error: &IndexError) -> bool {
    match error.kind {
        ErrorKind::RemoteStatusException(status) => status == 429 || status >= 500,
        ErrorKind::HttpHostConnectException => true,
        _ => false,
    }
}

fn not_opensearch() -> IndexError {
    IndexError::of(ErrorKind::Exception, NOT_OPENSEARCH)
}

/// OpenSearch's exponential backoff from `first`, before the retry after `tried` others.
fn pause(first: Duration, tried: u32) -> Duration {
    let more = (0.8 * f64::from(tried)).exp().floor() - 1.0;
    first + Duration::from_millis(10).mul_f64(more)
}

/// Refuses a remote older than Elasticsearch 7, whose answers nobody tested. OpenSearch names its `distribution`.
fn check_version(root: &[u8]) -> Result<(), IndexError> {
    let root: Value = serde_json::from_slice(root).map_err(|_| not_opensearch())?;
    let version = &root["version"];
    let number = version["number"].as_str().ok_or_else(not_opensearch)?;
    let major = number
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok());
    if version["distribution"].is_null() && major.is_none_or(|major| major < 7) {
        return Err(IndexError::illegal_argument(format!(
            "the remote runs Elasticsearch [{number}]: Edgewit reads from Elasticsearch 7 or later"
        )));
    }
    Ok(())
}

/// The failed shards as OpenSearch's reindex answers them. A shard without a copy is in no list, only in the counts.
fn failures(shards: &Shards) -> Vec<Value> {
    let lost = shards.total.saturating_sub(shards.successful);
    if lost > 0 && shards.failures.is_empty() {
        let reason = format!("{lost} of {} shards could not be searched", shards.total);
        let reason = json!({"type": "runtime_exception", "reason": reason});
        return vec![json!({"status": 500, "reason": reason})];
    }
    shards
        .failures
        .iter()
        .map(|failure| {
            let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            let reason = &failure["reason"];
            json!({
                "index": failure["index"],
                "shard": failure["shard"],
                "node": failure["node"],
                "status": 500,
                "reason": {
                    "type": "runtime_exception",
                    "reason": format!("{}: {}", text(&reason["type"]), text(&reason["reason"])),
                },
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
