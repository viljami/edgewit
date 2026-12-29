//! `compare`'s ingest: `_bulk`-loads the corpus into one server or, in turns, into every node of a cluster.

use std::{
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio::task::JoinSet;

use crate::{
    compare::{Options, request},
    corpus::Source,
    target::{Api, Target},
    workload,
};

/// Documents between two lines of progress.
const PROGRESS: u64 = 10_000_000;

/// Recreates the index on `target` and `_bulk`-loads the corpus with `options.clients` requests in flight; returns
/// how many documents it loaded once all of them are searchable.
pub async fn run(
    client: &reqwest::Client,
    target: &Target,
    options: &Options,
) -> Result<u64, Box<dyn Error>> {
    let mut source = Source::open(options)?;
    let (delete, create, body) = target.create_index(options.layout);
    let _ = client.delete(&delete).send().await?;
    let method = match target.api {
        Api::OpenSearch => reqwest::Method::PUT,
        Api::Quickwit => reqwest::Method::POST,
    };
    request(client, method, &create, body).await?;
    copies_ready(client, target, options).await?;
    let target = Arc::new(target.clone());
    let started = Instant::now();
    let (mut loaded, mut reported) = (0_u64, 0_u64);
    let mut in_flight = JoinSet::new();
    let mut nodes = target.nodes.iter().cycle();
    while let Some(batch) = source.next(options.bulk)? {
        loaded += batch.len();
        if in_flight.len() >= options.clients
            && let Some(done) = in_flight.join_next().await
        {
            done??;
        }
        let node = nodes.next().map_or("", String::as_str);
        let url = format!("{}/_bulk", target.index_url(node));
        let (client, target) = (client.clone(), Arc::clone(&target));
        in_flight.spawn(async move {
            let documents = batch.documents(&target)?;
            bulk(&client, &url, documents).await
        });
        if loaded - reported >= PROGRESS {
            reported = loaded;
            eprintln!(
                "sent {loaded} docs in {:.0} s",
                started.elapsed().as_secs_f64()
            );
        }
    }
    while let Some(done) = in_flight.join_next().await {
        done??;
    }
    searchable(client, &target, loaded).await?;
    copies_ready(client, &target, options).await?;
    Ok(loaded)
}

/// Waits until every copy of the index is in sync, so an ingest with replicas writes to all of them.
async fn copies_ready(
    client: &reqwest::Client,
    target: &Target,
    options: &Options,
) -> Result<(), String> {
    if target.api == Api::Quickwit || options.layout.replicas == 0 {
        return Ok(());
    }
    let url = format!(
        "{}/_cluster/health/{}?wait_for_status=green&timeout=30m",
        target.url(),
        workload::INDEX
    );
    request(client, reqwest::Method::GET, &url, String::new())
        .await
        .map(drop)
}

/// Waits until `target` searches all `loaded` documents: OpenSearch-style servers refresh on request, Quickwit
/// commits on its own timeout, so `compare` counts until the total is there.
async fn searchable(
    client: &reqwest::Client,
    target: &Target,
    loaded: u64,
) -> Result<(), Box<dyn Error>> {
    if target.api == Api::OpenSearch {
        let url = format!("{}/_refresh", target.index_url(target.url()));
        request(client, reqwest::Method::POST, &url, String::new()).await?;
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_mins(10);
    while count(client, target).await? < loaded {
        if Instant::now() > deadline {
            return Err(format!(
                "{} never made all {loaded} documents searchable",
                target.name
            )
            .into());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(())
}

/// Sends one `_bulk` request. Documents the server turns away with 429 (Quickwit's ingest rate limit, on the whole
/// request or per item) go again after a pause that doubles up to five seconds, at most 100 times.
async fn bulk(client: &reqwest::Client, url: &str, batch: Vec<String>) -> Result<(), String> {
    let mut pending = batch;
    let mut pause = Duration::from_millis(100);
    for _ in 0..100 {
        match request(
            client,
            reqwest::Method::POST,
            url,
            workload::bulk_body(&pending),
        )
        .await
        {
            Ok(answer) => pending = rate_limited(&answer, pending)?,
            Err(err) if err.contains(" 429 ") => {}
            Err(err) => return Err(err),
        }
        if pending.is_empty() {
            return Ok(());
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_secs(5));
    }
    Err(format!(
        "{url}: {} documents still rate limited",
        pending.len()
    ))
}

/// The documents of `batch` that a `_bulk` answer turned away with 429, to send again; any other failed item is an
/// error.
pub(crate) fn rate_limited(answer: &str, batch: Vec<String>) -> Result<Vec<String>, String> {
    let value: Value =
        serde_json::from_str(answer).map_err(|err| format!("_bulk answer: {err}"))?;
    if value["errors"].as_bool() == Some(false) {
        return Ok(Vec::new());
    }
    let items = value["items"].as_array().map_or(&[][..], Vec::as_slice);
    if items.len() != batch.len() {
        return Err(format!("_bulk had errors: {answer:.500}"));
    }
    let mut again = Vec::new();
    for (item, document) in items.iter().zip(batch) {
        let status = item["index"]["status"].as_u64().unwrap_or(0);
        if status == 429 {
            again.push(document);
        } else if !(200..300).contains(&status) {
            return Err(format!("_bulk item failed: {item}"));
        }
    }
    Ok(again)
}

/// The documents already in the index.
pub async fn count(client: &reqwest::Client, target: &Target) -> Result<u64, Box<dyn Error>> {
    let url = format!("{}/_count", target.index_url(target.url()));
    let answer = request(client, reqwest::Method::GET, &url, String::new()).await?;
    let value: Value = serde_json::from_str(&answer)?;
    Ok(value["count"].as_u64().unwrap_or(0))
}

#[cfg(test)]
mod tests;
