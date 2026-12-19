//! `edgewit-sidecar`: streams NATS `JetStream` (`nats`) or Apache Iggy (`iggy`) into Edgewit's `_bulk`, acknowledging
//! each message to its broker only after Edgewit acknowledged its document (spec §9 M17, ADR 0030). Configured by
//! environment variables only; `--help` lists them.

mod backoff;
mod bulk;
mod config;
mod edgewit;
mod iggy;
mod nats;
mod shutdown;

use std::process::ExitCode;

use edgewit::Edgewit;
use shutdown::Shutdown;

const USAGE: &str = "\
Usage: edgewit-sidecar <nats|iggy>

Streams messages into Edgewit's _bulk as `create`s with an _id from the message's place in its broker, and
acknowledges each message only after Edgewit acknowledged its document. A message that is not a JSON object, or
that Edgewit rejects with a 4xx other than 404, 409 and 429, is logged and acknowledged without a document.

Edgewit:
  EDGEWIT_URL               http://host:port (default http://127.0.0.1:9200)
  EDGEWIT_INDEX             the index to write to (required; never created by the sidecar)
  EDGEWIT_USERNAME          the internal user to send as HTTP Basic (default admin)
  EDGEWIT_PASSWORD          its password, or EDGEWIT_PASSWORD_FILE: a file holding it; unset sends none
  SIDECAR_BATCH_DOCS        messages per _bulk request, 1 to 1000 (default 500)
  SIDECAR_BATCH_BYTES       document bytes per _bulk request, at most 4194304 (the default)
  SIDECAR_BATCH_WAIT_MS     how long to wait for a batch to fill (default 500)
  SIDECAR_LOG_LEVEL         error, warn, info (default), debug or trace

nats (NATS JetStream, a durable pull consumer with explicit acks):
  NATS_URL                  default nats://127.0.0.1:4222; user:password@ or a token in the URL
  NATS_STREAM               the stream to read (required)
  NATS_CONSUMER             the durable consumer, created when missing (default edgewit)
  NATS_FILTER_SUBJECT       only the stream's messages on this subject

iggy (Apache Iggy over TCP, a consumer whose offsets the server keeps):
  IGGY_ADDRESS              host:port of the TCP listener (default 127.0.0.1:8090)
  IGGY_USERNAME             default iggy
  IGGY_PASSWORD             or IGGY_PASSWORD_FILE: a file holding it (required)
  IGGY_STREAM, IGGY_TOPIC   what to read; every partition of the topic (required)
  IGGY_CONSUMER             the consumer's name (default edgewit)
";

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str);
    match command {
        Some("--version" | "-V") => {
            println!("edgewit-sidecar {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some("nats" | "iggy") if args.len() == 1 => {}
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    }
    let env = |name: &str| std::env::var(name).ok();
    match run(command == Some("nats"), &env).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("edgewit-sidecar: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run(nats: bool, env: config::Env<'_>) -> Result<(), String> {
    let sink = config::Sink::from_env(env)?;
    let level = match env("SIDECAR_LOG_LEVEL").as_deref().unwrap_or("info") {
        "error" => tracing::Level::ERROR,
        "warn" => tracing::Level::WARN,
        "info" => tracing::Level::INFO,
        "debug" => tracing::Level::DEBUG,
        "trace" => tracing::Level::TRACE,
        other => {
            return Err(format!(
                "SIDECAR_LOG_LEVEL: {other}: expected error, warn, info, debug or trace"
            ));
        }
    };
    let batch = sink.batch;
    let index = sink.index.clone();
    if nats {
        let source = config::Nats::from_env(env)?;
        init_logging(level);
        tracing::info!(edgewit = %sink.url, %index, "edgewit-sidecar nats starting");
        let edgewit = Edgewit::new(sink);
        nats::run(&edgewit, batch, &source, &Shutdown::on_signals()).await
    } else {
        let source = config::Iggy::from_env(env)?;
        init_logging(level);
        tracing::info!(edgewit = %sink.url, %index, "edgewit-sidecar iggy starting");
        let edgewit = Edgewit::new(sink);
        iggy::run(&edgewit, batch, &source, &Shutdown::on_signals()).await
    }
}

fn init_logging(level: tracing::Level) {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(level)
        .init();
}
