//! The memory benchmark (spec §8a).
//!
//! `edgewit-bench run [--image IMAGE] [--docs N] [--step N] [--csv PATH]` starts the image on a fresh volume, creates
//! one index, `_bulk`-loads a deterministic dataset in steps and, after each step, records the container's RSS (from
//! its cgroup) and the data directory's size. It replaces this architecture's rows in the CSV and prints the idle RSS
//! after the last commit.
//!
//! `edgewit-bench compare --data PATH ...` loads OpenSearch Benchmark's `http_logs` corpus into Edgewit, OpenSearch,
//! Quickwit and Elasticsearch and compares ingest, search latency, memory, disk and starts (`compare`,
//! `docs/benchmarks.md`). `edgewit-bench medians CSV...` puts the medians of several runs in one report.
//!
//! `edgewit-bench layout [--url URL] ...` compares range searches on one large index against one index per month
//! (`layout`, #141).
//!
//! `edgewit-bench chart PATH` prints the CSV as Mermaid `xychart`s, one per architecture, for the CI job summary and
//! `docs/benchmarks.md`.

mod cgroup;
mod chart;
mod compare;
mod container;
mod corpus;
mod dataset;
mod ingest;
mod layout;
mod load;
mod medians;
mod quickwit;
mod readings;
mod report;
mod sensors;
mod target;
mod workload;

use std::{env, error::Error, fs, process::ExitCode, time::Duration};

use chart::Row;
use container::Container;

/// Documents per `_bulk` request.
const REQUEST_DOCS: u64 = 10_000;

struct Options {
    image: String,
    docs: u64,
    step: u64,
    csv: String,
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("run") => options(&args[1..]).and_then(|options| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(run(&options))
        }),
        Some("compare") => compare::options(&args[1..]).and_then(|options| {
            let runs = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(compare::run(&options))?;
            let report = report::markdown(&runs);
            if let Some(dir) = std::path::Path::new(&options.out).parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(&options.out, &report)?;
            let csv = std::path::Path::new(&options.out).with_extension("csv");
            fs::write(csv, medians::csv(&runs))?;
            print!("{report}");
            Ok(())
        }),
        Some("medians") => args[1..]
            .iter()
            .map(fs::read_to_string)
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
            .and_then(|files| medians::markdown(&files).map_err(Into::into))
            .map(|report| print!("{report}")),
        Some("layout") => layout::options(&args[1..]).and_then(|options| {
            let report = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(layout::run(&options))?;
            if let Some(dir) = std::path::Path::new(&options.out).parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(&options.out, &report)?;
            print!("{report}");
            Ok(())
        }),
        Some("chart") if args.len() == 2 => fs::read_to_string(&args[1])
            .map_err(Into::into)
            .and_then(|csv| {
                print!("{}", chart::render(&chart::parse(&csv)?));
                Ok(())
            }),
        _ => Err("usage: edgewit-bench run [--image IMAGE] [--docs N] [--step N] [--csv PATH] | chart PATH | \
                  compare (--data PATH | --readings N) [--docs N] [--grow-to N] [--shards N] [--replicas N] [--bulk N] [--clients N] [--warmup N] [--iterations N] \
                  [--edgewit URL,URL|none] [--opensearch URL,URL|none] [--quickwit URL|none] [--edgewit-container NAME] \
                  [--opensearch-container NAME] [--quickwit-container NAME] [--elasticsearch URL,URL|none] [--elasticsearch-container NAME] [--skip-ingest true] [--load 1,4,16] \
                  [--load-seconds N] [--out PATH] | medians CSV... | layout [--url URL] [--sensors N] [--days N] \
                  [--interval-secs N] [--bulk N] [--warmup N] [--iterations N] [--skip-ingest true] [--out PATH]"
            .into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("edgewit-bench: {err}");
            ExitCode::FAILURE
        }
    }
}

fn options(args: &[String]) -> Result<Options, Box<dyn Error>> {
    let mut options = Options {
        image: "edgewit:local".to_owned(),
        docs: 1_000_000,
        step: 100_000,
        csv: "bench/memory.csv".to_owned(),
    };
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(format!("{} needs a value", pair[0]).into());
        };
        match flag.as_str() {
            "--image" => options.image.clone_from(value),
            "--docs" => options.docs = value.parse()?,
            "--step" => options.step = value.parse()?,
            "--csv" => options.csv.clone_from(value),
            _ => return Err(format!("unknown flag {flag}").into()),
        }
    }
    if options.step == 0 || !options.step.is_multiple_of(REQUEST_DOCS) {
        return Err(format!("--step must be a positive multiple of {REQUEST_DOCS}").into());
    }
    Ok(options)
}

async fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    let arch = chart::arch();
    let container = Container::start(&options.image)?;
    let base = format!("http://127.0.0.1:{}", container.port()?);
    let client = reqwest::Client::new();
    wait_until_up(&client, &base).await?;
    send(
        &client,
        reqwest::Method::PUT,
        &format!("{base}/bench"),
        dataset::index(),
    )
    .await?;

    let mut rows = Vec::new();
    let mut loaded = 0;
    while loaded < options.docs {
        let end = (loaded + options.step).min(options.docs);
        while loaded < end {
            let next = (loaded + REQUEST_DOCS).min(end);
            let answer = send(
                &client,
                reqwest::Method::POST,
                &format!("{base}/bench/_bulk"),
                dataset::bulk(loaded..next),
            )
            .await?;
            if answer.contains("\"errors\":true") {
                return Err(format!("bulk {loaded}..{next} had errors: {answer:.500}").into());
            }
            loaded = next;
        }
        let row = Row {
            docs: loaded,
            rss_bytes: cgroup::rss(&container.exec(&["sh", "-c", cgroup::READ_STAT])?)?,
            disk_bytes: container.disk_bytes()?,
            arch: arch.clone(),
        };
        eprintln!(
            "{} docs: rss {} MiB, disk {} MiB",
            row.docs,
            row.rss_bytes >> 20,
            row.disk_bytes >> 20
        );
        rows.push(row);
    }
    send(
        &client,
        reqwest::Method::POST,
        &format!("{base}/bench/_refresh"),
        String::new(),
    )
    .await?;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let idle = cgroup::rss(&container.exec(&["sh", "-c", cgroup::READ_STAT])?)?;
    println!(
        "Idle RSS after the last commit ({arch}, {loaded} docs): {} MiB",
        idle >> 20
    );

    let existing = fs::read_to_string(&options.csv).unwrap_or_default();
    let mut all: Vec<Row> = chart::parse(&existing)?
        .into_iter()
        .filter(|row| row.arch != arch)
        .collect();
    all.extend(rows);
    if let Some(dir) = std::path::Path::new(&options.csv).parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&options.csv, chart::to_csv(&all))?;
    Ok(())
}

async fn wait_until_up(client: &reqwest::Client, base: &str) -> Result<(), Box<dyn Error>> {
    for _ in 0..300 {
        if let Ok(response) = client.get(format!("{base}/_cluster/health")).send().await
            && response
                .text()
                .await
                .is_ok_and(|body| body.contains("\"green\""))
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("the server did not come up within 30 s".into())
}

async fn send(
    client: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    body: String,
) -> Result<String, Box<dyn Error>> {
    let response = client
        .request(method.clone(), url)
        .header("content-type", "application/x-ndjson")
        .body(body)
        .send()
        .await?;
    let status = response.status();
    let text = response.text().await?;
    if !status.is_success() {
        return Err(format!("{method} {url}: {status} {text:.500}").into());
    }
    Ok(text)
}
