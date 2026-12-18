//! `edgewit-bench compare`: loads the same corpus into Edgewit, OpenSearch and Quickwit, one after the other, and runs the same
//! searches on each (`workload`), measuring ingest time, search latency, memory and disk (`report`).
//!
//! The servers run elsewhere (see `bench/compare/`); this only talks HTTP to them and, given their container names,
//! reads memory and disk with `docker exec`.

use std::{
    error::Error,
    fs::File,
    io::{BufRead, BufReader},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio::task::JoinSet;

use crate::{
    cgroup, container, load,
    report::{Run, Timing},
    target::{Api, Target},
    workload,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub targets: Vec<Target>,
    /// The corpus: one JSON document per line, as OpenSearch Benchmark's decompressed `documents-*.json`.
    pub data: String,
    /// Load at most this many documents.
    pub docs: Option<u64>,
    /// Documents per `_bulk` request.
    pub bulk: usize,
    /// `_bulk` requests in flight at once.
    pub clients: usize,
    pub warmup: u32,
    pub iterations: u32,
    /// Keep each server's index and only run the searches.
    pub skip_ingest: bool,
    /// Client counts for the load runs (`--load 1,4,16`); none skips them.
    pub load: Vec<usize>,
    /// How long each load run lasts.
    pub load_time: Duration,
    pub out: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            targets: Target::defaults(),
            data: String::new(),
            docs: None,
            bulk: 5000,
            clients: 4,
            warmup: 10,
            iterations: 50,
            skip_ingest: false,
            load: Vec::new(),
            load_time: Duration::from_secs(20),
            out: "bench/compare.md".to_owned(),
        }
    }
}

/// Parses `compare`'s flags.
///
/// # Errors
///
/// An unknown flag, a missing value or a number that does not parse.
pub fn options(args: &[String]) -> Result<Options, Box<dyn Error>> {
    let mut options = Options::default();
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(format!("{} needs a value", pair[0]).into());
        };
        let target = |name: &str| format!("--{name}");
        match flag.as_str() {
            "--data" => options.data.clone_from(value),
            "--docs" => options.docs = Some(value.parse()?),
            "--bulk" => options.bulk = value.parse()?,
            "--clients" => options.clients = value.parse()?,
            "--warmup" => options.warmup = value.parse()?,
            "--iterations" => options.iterations = value.parse()?,
            "--skip-ingest" => options.skip_ingest = value.parse()?,
            "--load" => {
                options.load = value.split(',').map(str::parse).collect::<Result<_, _>>()?;
            }
            "--load-seconds" => options.load_time = Duration::from_secs(value.parse()?),
            "--out" => options.out.clone_from(value),
            flag => {
                let Some(found) = options.targets.iter_mut().find(|found| {
                    flag == target(&found.name)
                        || flag == format!("{}-container", target(&found.name))
                }) else {
                    return Err(format!("unknown flag {flag}").into());
                };
                if flag.ends_with("-container") {
                    found.container = Some(value.clone());
                } else {
                    found.url.clone_from(value);
                }
            }
        }
    }
    options.targets.retain(|target| target.url != "none");
    if options.data.is_empty() && !options.skip_ingest {
        return Err("--data PATH is required unless --skip-ingest true".into());
    }
    if options.load.contains(&0) {
        return Err("--load client counts must be positive".into());
    }
    if options.bulk == 0 || options.clients == 0 || options.iterations == 0 {
        return Err("--bulk, --clients and --iterations must be positive".into());
    }
    Ok(options)
}

/// Runs the comparison and returns the Markdown report.
///
/// # Errors
///
/// A server that does not answer, a failed request or `_bulk` item, or a `docker exec` that fails.
pub async fn run(options: &Options) -> Result<String, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let mut runs = Vec::new();
    for target in &options.targets {
        eprintln!("== {} at {}", target.name, target.url);
        let mut run = Run {
            server: target.name.clone(),
            ..Run::default()
        };
        if options.skip_ingest {
            run.docs = count(&client, target).await?;
        } else {
            let started = Instant::now();
            run.docs = ingest(&client, target, options).await?;
            run.ingest = started.elapsed();
            eprintln!(
                "loaded {} docs in {:.1} s",
                run.docs,
                run.ingest.as_secs_f64()
            );
        }
        run.rss_after_ingest = rss(target)?;
        run.disk_bytes = disk(target)?;
        for search in workload::searches() {
            run.timings
                .push(measure(&client, target, &search, options).await?);
        }
        let workload = Arc::new(load::Workload {
            url: target.search_url(),
            bodies: workload::searches()
                .iter()
                .map(|search| target.search_body(&search.body.to_string()))
                .collect(),
        });
        for &clients in &options.load {
            let measured =
                load::run(&client, Arc::clone(&workload), clients, options.load_time).await;
            eprintln!(
                "load {clients:>3} clients: {:.1} requests/s, p50 {:.2} ms, p99 {:.2} ms, {} errors",
                measured.throughput(),
                millis(measured.percentile(50)),
                millis(measured.percentile(99)),
                measured.errors
            );
            run.loads.push(measured);
        }
        run.rss_after_searches = rss(target)?;
        runs.push(run);
    }
    Ok(crate::report::markdown(&runs))
}

/// Recreates the index on `target` and `_bulk`-loads the corpus with `options.clients` requests in flight; returns
/// how many documents it loaded once all of them are searchable.
async fn ingest(
    client: &reqwest::Client,
    target: &Target,
    options: &Options,
) -> Result<u64, Box<dyn Error>> {
    let (delete, create, body) = target.create_index();
    let _ = client.delete(&delete).send().await?;
    let method = match target.api {
        Api::OpenSearch => reqwest::Method::PUT,
        Api::Quickwit => reqwest::Method::POST,
    };
    request(client, method, &create, body).await?;
    let mut lines = BufReader::new(File::open(&options.data)?).lines();
    let limit = options.docs.unwrap_or(u64::MAX);
    let mut loaded = 0_u64;
    let mut in_flight = JoinSet::new();
    let url = format!("{}/_bulk", target.index_url());
    loop {
        let mut batch = Vec::with_capacity(options.bulk);
        while batch.len() < options.bulk && loaded < limit {
            match lines.next() {
                Some(line) => {
                    let line = line?;
                    if !line.trim().is_empty() {
                        batch.push(target.document(line)?);
                        loaded += 1;
                    }
                }
                None => break,
            }
        }
        if batch.is_empty() {
            break;
        }
        if in_flight.len() >= options.clients
            && let Some(done) = in_flight.join_next().await
        {
            done??;
        }
        let (client, url) = (client.clone(), url.clone());
        in_flight.spawn(async move { bulk(&client, &url, batch).await });
    }
    while let Some(done) = in_flight.join_next().await {
        done??;
    }
    searchable(client, target, loaded).await?;
    Ok(loaded)
}

/// Waits until `target` searches all `loaded` documents: OpenSearch-style servers refresh on request, Quickwit
/// commits on its own timeout, so `compare` counts until the total is there.
async fn searchable(
    client: &reqwest::Client,
    target: &Target,
    loaded: u64,
) -> Result<(), Box<dyn Error>> {
    if target.api == Api::OpenSearch {
        let url = format!("{}/_refresh", target.index_url());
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
async fn count(client: &reqwest::Client, target: &Target) -> Result<u64, Box<dyn Error>> {
    let url = format!("{}/_count", target.index_url());
    let answer = request(client, reqwest::Method::GET, &url, String::new()).await?;
    let value: Value = serde_json::from_str(&answer)?;
    Ok(value["count"].as_u64().unwrap_or(0))
}

/// Runs `search` `options.warmup` times unmeasured, then `options.iterations` times measured.
async fn measure(
    client: &reqwest::Client,
    target: &Target,
    search: &workload::Search,
    options: &Options,
) -> Result<Timing, Box<dyn Error>> {
    let url = target.search_url();
    let body = target.search_body(&search.body.to_string());
    let mut latencies = Vec::new();
    let mut total = String::new();
    for run in 0..options.warmup + options.iterations {
        let started = Instant::now();
        let response = client
            .post(&url)
            .header("content-type", "application/json")
            .body(body.clone())
            .send()
            .await?;
        let text = response.text().await?;
        let elapsed = started.elapsed();
        if run >= options.warmup {
            latencies.push(elapsed);
        }
        total = summary(&text);
    }
    latencies.sort();
    let timing = Timing {
        name: search.name.to_owned(),
        latencies,
        total,
    };
    eprintln!(
        "{:<36} p50 {:>8.2} ms  p90 {:>8.2} ms  total {}",
        timing.name,
        millis(timing.percentile(50)),
        millis(timing.percentile(90)),
        timing.total
    );
    Ok(timing)
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// `hits.total` as `value relation`, or the error's type.
pub(crate) fn summary(answer: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(answer) else {
        return "not JSON".to_owned();
    };
    if let Some(kind) = value["error"]["type"].as_str() {
        return format!("error {kind}");
    }
    let total = &value["hits"]["total"];
    format!(
        "{} {}",
        total["value"].as_u64().unwrap_or(0),
        total["relation"].as_str().unwrap_or("?")
    )
}

fn rss(target: &Target) -> Result<Option<u64>, Box<dyn Error>> {
    let Some(name) = &target.container else {
        return Ok(None);
    };
    let stat = container::docker(&["exec", name, "sh", "-c", cgroup::READ_STAT])?;
    Ok(Some(cgroup::rss(&stat)?))
}

fn disk(target: &Target) -> Result<Option<u64>, Box<dyn Error>> {
    let Some(name) = &target.container else {
        return Ok(None);
    };
    let du = container::docker(&["exec", name, "du", "-sb", &target.data_dir])?;
    let bytes = du
        .split_whitespace()
        .next()
        .ok_or_else(|| format!("no size in {du:?}"))?;
    Ok(Some(bytes.parse()?))
}

pub(crate) async fn request(
    client: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    body: String,
) -> Result<String, String> {
    let kind = if url.ends_with("_bulk") {
        "application/x-ndjson"
    } else {
        "application/json"
    };
    let response = client
        .request(method.clone(), url)
        .header("content-type", kind)
        .body(body)
        .send()
        .await
        .map_err(|err| format!("{method} {url}: {err}"))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|err| format!("{method} {url}: {err}"))?;
    if !status.is_success() {
        return Err(format!("{method} {url}: {status} {text:.500}"));
    }
    Ok(text)
}

#[cfg(test)]
mod tests;
