//! `edgewit-bench compare`: loads the same corpus into Edgewit, OpenSearch, Quickwit and Elasticsearch, one after the
//! other, and runs the same searches on each (`workload`), measuring ingest time, search latency, memory, disk and how
//! long a start takes (`report`).
//!
//! The servers run elsewhere (see `bench/compare/`); this only talks HTTP to them and, given their container names,
//! reads memory and disk with `docker exec` and starts them again. Without a container name, disk comes from `_stats`, and
//! memory and starts are left out.

use std::{
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{
    cgroup, container, ingest, load,
    report::{Run, Timing},
    target::{Api, Target},
    workload,
};

/// How long a server may take to start.
const LONGEST_START: Duration = Duration::from_mins(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub targets: Vec<Target>,
    /// The corpus: one JSON document per line, as OpenSearch Benchmark's decompressed `documents-*.json`.
    pub data: String,
    /// Load this many generated sensor readings (`sensors`) in place of a corpus.
    pub readings: Option<u64>,
    /// Load at most this many documents.
    pub docs: Option<u64>,
    /// Grow the corpus to this many documents (`corpus`), instead of loading it as it is.
    pub grow_to: Option<u64>,
    pub layout: workload::Layout,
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
            readings: None,
            docs: None,
            grow_to: None,
            layout: workload::Layout::default(),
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
            "--readings" => {
                options.readings = Some(value.parse()?);
                options.layout.kind = workload::Kind::Readings;
            }
            "--docs" => options.docs = Some(value.parse()?),
            "--grow-to" => options.grow_to = Some(value.parse()?),
            "--shards" => options.layout.shards = value.parse()?,
            "--replicas" => options.layout.replicas = value.parse()?,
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
                    found.nodes = value.split(',').map(str::to_owned).collect();
                }
            }
        }
    }
    options.targets.retain(|target| target.url() != "none");
    if options.data.is_empty() == options.readings.is_none() && !options.skip_ingest {
        return Err(
            "one of --data PATH and --readings N is required unless --skip-ingest true".into(),
        );
    }
    if options.load.contains(&0) {
        return Err("--load client counts must be positive".into());
    }
    if options.grow_to == Some(0) || options.layout.shards == 0 {
        return Err("--grow-to and --shards must be positive".into());
    }
    if options.bulk == 0 || options.clients == 0 || options.iterations == 0 {
        return Err("--bulk, --clients and --iterations must be positive".into());
    }
    Ok(options)
}

/// Runs the comparison and returns what it measured on each server.
///
/// # Errors
///
/// A server that does not answer, a failed request or `_bulk` item, or a `docker exec` that fails.
pub async fn run(options: &Options) -> Result<Vec<Run>, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let mut runs = Vec::new();
    for target in &options.targets {
        eprintln!("== {} at {}", target.name, target.nodes.join(", "));
        let mut run = Run {
            server: target.name.clone(),
            ..Run::default()
        };
        if options.skip_ingest {
            run.docs = ingest::count(&client, target).await?;
        } else {
            run.rss_idle = rss(target)?;
            let started = Instant::now();
            run.docs = ingest::run(&client, target, options).await?;
            run.ingest = started.elapsed();
            eprintln!(
                "loaded {} docs in {:.1} s",
                run.docs,
                run.ingest.as_secs_f64()
            );
        }
        run.rss_after_ingest = rss(target)?;
        run.disk_bytes = disk(&client, target).await?;
        for search in workload::searches(options.layout.kind) {
            run.timings
                .push(measure(&client, target, &search, options).await?);
        }
        let workload = Arc::new(load::Workload {
            urls: target
                .nodes
                .iter()
                .map(|node| target.search_url(node))
                .collect(),
            bodies: workload::searches(options.layout.kind)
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
        run.start = start(&client, target).await?;
        runs.push(run);
    }
    Ok(runs)
}

/// Runs `search` `options.warmup` times unmeasured, then `options.iterations` times measured.
async fn measure(
    client: &reqwest::Client,
    target: &Target,
    search: &workload::Search,
    options: &Options,
) -> Result<Timing, Box<dyn Error>> {
    let url = target.search_url(target.url());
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

/// How long after its container starts again `target` finds as many documents as before.
async fn start(
    client: &reqwest::Client,
    target: &Target,
) -> Result<Option<Duration>, Box<dyn Error>> {
    let Some(name) = &target.container else {
        return Ok(None);
    };
    let before = ingest::count(client, target).await?;
    container::docker(&["stop", name])?;
    container::docker(&["start", name])?;
    let started = Instant::now();
    while started.elapsed() < LONGEST_START {
        if ingest::count(client, target)
            .await
            .is_ok_and(|found| found == before)
        {
            return Ok(Some(started.elapsed()));
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err(format!("{name} did not find {before} documents after its start").into())
}

/// The size of the data directory of a container, or what `_stats` counts for all copies of the index on a cluster.
async fn disk(client: &reqwest::Client, target: &Target) -> Result<Option<u64>, Box<dyn Error>> {
    if let Some(name) = &target.container {
        let du = container::docker(&["exec", name, "du", "-sb", &target.data_dir])?;
        let bytes = du
            .split_whitespace()
            .next()
            .ok_or_else(|| format!("no size in {du:?}"))?;
        return Ok(Some(bytes.parse()?));
    }
    if target.api == Api::Quickwit {
        return Ok(None);
    }
    let url = format!("{}/_stats/store", target.index_url(target.url()));
    let answer = request(client, reqwest::Method::GET, &url, String::new()).await?;
    Ok(store_size(&answer))
}

/// The bytes of all copies in a `_stats` answer.
pub(crate) fn store_size(answer: &str) -> Option<u64> {
    let value: Value = serde_json::from_str(answer).ok()?;
    value["_all"]["total"]["store"]["size_in_bytes"].as_u64()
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
