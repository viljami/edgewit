//! Edgewit server binary: loads the configuration, binds `config.bind` and serves `edgewit::app()` (ADR 0001, 0003).

use std::process::ExitCode;

use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("edgewit {}", edgewit_core::VERSION);
        return ExitCode::SUCCESS;
    }
    let env = std::env::vars_os().map(|(name, value)| {
        (
            name.to_string_lossy().into_owned(),
            value.to_string_lossy().into_owned(),
        )
    });
    let config = match edgewit::config::load(args, env) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("edgewit: {err}");
            return ExitCode::FAILURE;
        }
    };
    edgewit::logging::init(config.log.level);
    let listener = match TcpListener::bind(config.bind).await {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("edgewit: cannot bind {}: {err}", config.bind);
            return ExitCode::FAILURE;
        }
    };
    tracing::info!("listening on {}", config.bind);
    edgewit::serve(listener, edgewit::app(), edgewit::shutdown::signal()).await;
    ExitCode::SUCCESS
}
