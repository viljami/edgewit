//! The scroll that reads a remote index: OpenSearch's own requests, one batch at a time.

use std::time::Duration;

use axum::http::Method;
use edgewit_core::{
    error::{ErrorKind, IndexError},
    progress::Progress,
};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};

use super::{Request, connection::Connection};
use crate::sm_jobs::encode;

/// What a request without a query copies.
pub(super) const ALL: &str = r#"{"match_all":{}}"#;

/// How often a remote that answers 429 is asked again, as in OpenSearch.
const RETRIES: u32 = 10;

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
    id: Option<String>,
    /// How often the remote was too busy and was asked again.
    pub retries: u64,
}

impl<'a> Scroll<'a> {
    pub fn new(connection: Connection<'a>, request: &'a Request, progress: &'a Progress) -> Self {
        Self {
            connection,
            request,
            progress,
            id: None,
            retries: 0,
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
        Ok(Page {
            timed_out: answer.timed_out,
            failures: failures(&answer.shards),
            total: answer.hits.total.value,
            hits: answer.hits.hits,
        })
    }

    /// Sends a search again while the remote is too busy, waiting longer each time as OpenSearch does: from half a
    /// second to 14 seconds.
    async fn patiently(&mut self, path: &str, body: String) -> Result<Vec<u8>, IndexError> {
        for tried in 0..RETRIES {
            let answer = self.connection.ask(&Method::POST, path, body.clone()).await;
            let busy =
                matches!(&answer, Err(err) if err.kind == ErrorKind::RemoteStatusException(429));
            if !busy || self.progress.is_cancelled() {
                return answer;
            }
            tokio::time::sleep(pause(tried)).await;
            self.retries += 1;
        }
        self.connection.ask(&Method::POST, path, body).await
    }
}

fn not_opensearch() -> IndexError {
    IndexError::of(ErrorKind::Exception, NOT_OPENSEARCH)
}

/// OpenSearch's exponential backoff from 500 ms, before the retry after `tried` others.
fn pause(tried: u32) -> Duration {
    let more = (0.8 * f64::from(tried)).exp().floor() - 1.0;
    Duration::from_millis(500) + Duration::from_millis(10).mul_f64(more)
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
