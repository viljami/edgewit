//! `edgewit-bench compare`: loads the same corpus into Edgewit and OpenSearch, one after the other, and runs the same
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
    workload,
};

/// One server to measure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub url: String,
    /// The Docker container it runs in, for memory and disk; `None` skips those.
    pub container: Option<String>,
    /// Its data directory inside the container.
    pub data_dir: String,
    /// Query string appended to every measured `_search`, such as OpenSearch's `?request_cache=false`: repeating
    /// one search 50 times would otherwise measure a cache lookup, not the search.
    pub search_params: String,
}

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
            targets: vec![
                Target {
                    name: "edgewit".to_owned(),
                    url: "http://localhost:9200".to_owned(),
                    container: None,
                    data_dir: "/data".to_owned(),
                    search_params: String::new(),
                },
                Target {
                    name: "opensearch".to_owned(),
                    url: "http://localhost:9201".to_owned(),
                    container: None,
                    data_dir: "/usr/share/opensearch/data".to_owned(),
                    search_params: "?request_cache=false".to_owned(),
                },
            ],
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
            run.docs = count(&client, &target.url).await?;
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
            url: search_url(target),
            bodies: workload::searches()
                .iter()
                .map(|search| search.body.to_string())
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
/// how many documents it loaded.
async fn ingest(
    client: &reqwest::Client,
    target: &Target,
    options: &Options,
) -> Result<u64, Box<dyn Error>> {
    let index = format!("{}/{}", target.url, workload::INDEX);
    let _ = client.delete(&index).send().await?;
    request(client, reqwest::Method::PUT, &index, workload::index_body()).await?;
    let mut lines = BufReader::new(File::open(&options.data)?).lines();
    let limit = options.docs.unwrap_or(u64::MAX);
    let mut loaded = 0_u64;
    let mut in_flight = JoinSet::new();
    loop {
        let mut batch = Vec::with_capacity(options.bulk);
        while batch.len() < options.bulk && loaded < limit {
            match lines.next() {
                Some(line) => {
                    let line = line?;
                    if !line.trim().is_empty() {
                        batch.push(line);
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
        let (client, url) = (client.clone(), format!("{index}/_bulk"));
        in_flight.spawn(async move { bulk(&client, &url, &batch).await });
    }
    while let Some(done) = in_flight.join_next().await {
        done??;
    }
    request(
        client,
        reqwest::Method::POST,
        &format!("{index}/_refresh"),
        String::new(),
    )
    .await?;
    Ok(loaded)
}

async fn bulk(client: &reqwest::Client, url: &str, batch: &[String]) -> Result<(), String> {
    let answer = request(
        client,
        reqwest::Method::POST,
        url,
        workload::bulk_body(batch),
    )
    .await?;
    if answer.contains("\"errors\":true") {
        return Err(format!("_bulk had errors: {answer:.500}"));
    }
    Ok(())
}

/// The documents already in the index.
async fn count(client: &reqwest::Client, url: &str) -> Result<u64, Box<dyn Error>> {
    let answer = request(
        client,
        reqwest::Method::GET,
        &format!("{url}/{}/_count", workload::INDEX),
        String::new(),
    )
    .await?;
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
    let url = search_url(target);
    let body = search.body.to_string();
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

/// The `_search` URL of the workload's index on `target`, with its search parameters.
fn search_url(target: &Target) -> String {
    format!(
        "{}/{}/_search{}",
        target.url,
        workload::INDEX,
        target.search_params
    )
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
    let response = client
        .request(method.clone(), url)
        .header("content-type", "application/x-ndjson")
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
