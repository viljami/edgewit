//! `edgewit-bench layout`: range-query speed on one large index against one index per month (#141), the question
//! Ruuvi Home Lite needs answered before it moves to one index with `index.data.retention`.
//!
//! It loads the same synthetic readings (`readings`) into `layout-one` and into `layout-m-YYYY-MM`, then times
//! dashboard-style searches (a time window, per-sensor `date_histogram` with averages, and the latest reading) on
//! the one index, on the monthly indices by pattern (`layout-m-*`), and on only the months the window touches.

use std::{
    error::Error,
    fmt::Write,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    compare::{request, summary},
    readings::{self, START_MS},
    report::Timing,
};

const ONE: &str = "layout-one";
const MONTHLY: &str = "layout-m-";
const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub url: String,
    pub sensors: u64,
    pub days: i64,
    pub interval_secs: i64,
    /// Readings per `_bulk` request.
    pub bulk: u64,
    pub warmup: u32,
    pub iterations: u32,
    pub skip_ingest: bool,
    pub out: String,
}

/// Reads `layout`'s flags.
///
/// # Errors
///
/// An unknown flag, a flag without a value, or a value that does not parse.
pub fn options(args: &[String]) -> Result<Options, Box<dyn Error>> {
    let mut options = Options {
        url: "http://127.0.0.1:9200".to_owned(),
        sensors: 10,
        days: 365,
        interval_secs: 60,
        bulk: 10_000,
        warmup: 5,
        iterations: 20,
        skip_ingest: false,
        out: "bench/layout.md".to_owned(),
    };
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(format!("{} needs a value", pair[0]).into());
        };
        match flag.as_str() {
            "--url" => options.url.clone_from(value),
            "--sensors" => options.sensors = value.parse()?,
            "--days" => options.days = value.parse()?,
            "--interval-secs" => options.interval_secs = value.parse()?,
            "--bulk" => options.bulk = value.parse()?,
            "--warmup" => options.warmup = value.parse()?,
            "--iterations" => options.iterations = value.parse()?,
            "--skip-ingest" => options.skip_ingest = value.parse()?,
            "--out" => options.out.clone_from(value),
            _ => return Err(format!("unknown flag {flag}").into()),
        }
    }
    if options.sensors == 0 || options.days <= 0 || options.interval_secs <= 0 || options.bulk == 0
    {
        return Err("--sensors, --days, --interval-secs and --bulk must be positive".into());
    }
    Ok(options)
}

/// Loads both layouts (unless `skip_ingest`), runs every search on each and returns the Markdown report.
///
/// # Errors
///
/// A request that fails, or a search whose hit count differs between the layouts.
pub async fn run(options: &Options) -> Result<String, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let interval_ms = options.interval_secs * 1000;
    let end = START_MS + options.days * DAY_MS;
    let docs = u64::try_from(options.days * DAY_MS / interval_ms)? * options.sensors;
    let mut ingest = Duration::ZERO;
    if !options.skip_ingest {
        ingest = load(&client, options, docs, interval_ms, end).await?;
    }
    let mut rows = Vec::new();
    for (name, body, from) in searches(end) {
        let named: Vec<String> = readings::months_between(from.max(START_MS), end)
            .iter()
            .map(|month| format!("{MONTHLY}{month}"))
            .collect();
        let mut timings = Vec::new();
        for target in [ONE.to_owned(), format!("{MONTHLY}*"), named.join(",")] {
            timings.push(measure(&client, options, &target, &name, &body).await?);
        }
        if timings
            .iter()
            .any(|timing| timing.total != timings[0].total)
        {
            let totals: Vec<&str> = timings.iter().map(|timing| timing.total.as_str()).collect();
            return Err(format!("{name}: the layouts disagree on hits.total: {totals:?}").into());
        }
        rows.push((name, named.len(), timings));
    }
    Ok(report(options, docs, ingest, &rows))
}

/// Creates both layouts and loads `docs` readings into each, timed together.
async fn load(
    client: &reqwest::Client,
    options: &Options,
    docs: u64,
    interval_ms: i64,
    end: i64,
) -> Result<Duration, Box<dyn Error>> {
    let mapping = readings::mapping().to_string();
    let mut names = vec![ONE.to_owned()];
    names.extend(
        readings::months_between(START_MS, end)
            .iter()
            .map(|month| format!("{MONTHLY}{month}")),
    );
    for name in &names {
        let url = format!("{}/{name}", options.url);
        let _ = request(client, reqwest::Method::DELETE, &url, String::new()).await;
        request(client, reqwest::Method::PUT, &url, mapping.clone()).await?;
    }
    let started = Instant::now();
    let mut next = 0;
    while next < docs {
        let last = (next + options.bulk).min(docs);
        let (mut one, mut monthly) = (String::new(), String::new());
        for n in next..last {
            let (at, source) = readings::reading(n, options.sensors, interval_ms);
            writeln!(one, "{{\"index\":{{}}}}\n{source}")?;
            let month = readings::month(at);
            writeln!(
                monthly,
                "{{\"index\":{{\"_index\":\"{MONTHLY}{month}\"}}}}\n{source}"
            )?;
        }
        for (url, body) in [
            (format!("{}/{ONE}/_bulk", options.url), one),
            (format!("{}/_bulk", options.url), monthly),
        ] {
            let answer = request(client, reqwest::Method::POST, &url, body).await?;
            if answer.contains("\"errors\":true") {
                return Err(format!("bulk {next}..{last} had errors: {answer:.500}").into());
            }
        }
        next = last;
        if next % (options.bulk * 50) == 0 {
            eprintln!("loaded {next} of {docs} readings into each layout");
        }
    }
    let url = format!("{}/{ONE},{MONTHLY}*/_refresh", options.url);
    request(client, reqwest::Method::POST, &url, String::new()).await?;
    Ok(started.elapsed())
}

/// The searches: a name, the body, and where its time window starts (for the months it touches).
fn searches(end: i64) -> Vec<(String, Value, i64)> {
    let mut searches = Vec::new();
    for (window, days, interval) in [
        ("day", 1, "5m"),
        ("week", 7, "1h"),
        ("month", 30, "6h"),
        ("year", 365, "1d"),
    ] {
        let from = end - days * DAY_MS;
        let range = json!({"range": {"@timestamp": {"gte": from, "lt": end}}});
        searches.push((
            format!("count, last {window}"),
            json!({"size": 0, "track_total_hits": true, "query": range}),
            from,
        ));
        searches.push((
            format!("per-sensor {interval} averages, last {window}"),
            json!({"size": 0, "track_total_hits": true, "query": range, "aggs": {"sensors": {
                "terms": {"field": "sensorMac", "size": 100},
                "aggs": {"over_time": {
                    "date_histogram": {"field": "@timestamp", "fixed_interval": interval},
                    "aggs": {"temperature": {"avg": {"field": "temperature"}}, "humidity": {"avg": {"field": "humidity"}}}
                }}
            }}}),
            from,
        ));
    }
    searches.push((
        "latest reading".to_owned(),
        json!({"size": 1, "track_total_hits": true, "sort": [{"@timestamp": "desc"}]}),
        START_MS,
    ));
    searches
}

async fn measure(
    client: &reqwest::Client,
    options: &Options,
    target: &str,
    name: &str,
    body: &Value,
) -> Result<Timing, Box<dyn Error>> {
    let url = format!("{}/{target}/_search", options.url);
    let body = body.to_string();
    let mut latencies = Vec::new();
    let mut total = String::new();
    for run in 0..options.warmup + options.iterations {
        let started = Instant::now();
        let answer = request(client, reqwest::Method::POST, &url, body.clone()).await?;
        if run >= options.warmup {
            latencies.push(started.elapsed());
        }
        total = summary(&answer);
    }
    latencies.sort();
    let timing = Timing {
        name: name.to_owned(),
        latencies,
        total,
    };
    let target = if target.len() > 24 {
        "named months"
    } else {
        target
    };
    eprintln!(
        "{name:<44} {target:<14} p50 {:>8.2} ms  p90 {:>8.2} ms  {}",
        millis(timing.percentile(50)),
        millis(timing.percentile(90)),
        timing.total
    );
    Ok(timing)
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The Markdown report: setup, then one row per search with p50 / p90 per layout.
fn report(
    options: &Options,
    docs: u64,
    ingest: Duration,
    rows: &[(String, usize, Vec<Timing>)],
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# One index against monthly indices\n");
    let _ = writeln!(
        out,
        "{docs} readings in each layout: {} sensors, one reading per {} s, {} days from 2025-01-01. \
         {} warm-up and {} measured runs per search, one client; latencies are p50 / p90 in ms.",
        options.sensors, options.interval_secs, options.days, options.warmup, options.iterations
    );
    if ingest > Duration::ZERO {
        let _ = writeln!(
            out,
            "Loading both layouts (each reading twice) took {:.1} s.",
            ingest.as_secs_f64()
        );
    }
    let _ = writeln!(
        out,
        "\n| search | hits | one index | monthly, `{MONTHLY}*` | monthly, only the months touched |\n|---|---:|---:|---:|---:|"
    );
    for (name, months, timings) in rows {
        let cells: Vec<String> = timings
            .iter()
            .map(|timing| {
                format!(
                    "{:.1} / {:.1}",
                    millis(timing.percentile(50)),
                    millis(timing.percentile(90))
                )
            })
            .collect();
        let hits = timings[0].total.split(' ').next().unwrap_or("?");
        let _ = writeln!(
            out,
            "| {name} | {hits} | {} | {} | {} ({months}) |",
            cells[0], cells[1], cells[2]
        );
    }
    out
}
