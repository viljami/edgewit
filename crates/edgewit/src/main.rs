//! Edgewit server binary: loads the configuration, binds `config.bind` and serves `edgewit::app(engine)` (ADR 0001,
//! 0003). Recovery runs after the bind, so health reports red until it ends (ADR 0006).

use std::{process::ExitCode, sync::Arc, time::Duration};

use edgewit_core::{catalog::Catalog, engine::Engine};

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
    // Before bind, so a server that cannot persist metadata never accepts a request (ADR 0005).
    let catalog = match Catalog::open(&config.data_dir) {
        Ok(catalog) => Arc::new(catalog),
        Err(err) => {
            eprintln!("edgewit: cannot open data_dir: {err}");
            return ExitCode::FAILURE;
        }
    };
    let listener = match TcpListener::bind(config.bind).await {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("edgewit: cannot bind {}: {err}", config.bind);
            return ExitCode::FAILURE;
        }
    };
    tracing::info!("listening on {}", config.bind);
    let writer_memory = usize::try_from(config.writer_memory_mb << 20).unwrap_or(usize::MAX);
    let engine = Arc::new(Engine::new(catalog, &config.data_dir, writer_memory));
    tokio::spawn(recover(Arc::clone(&engine)));
    tokio::spawn(refresh_scheduler(Arc::clone(&engine)));
    edgewit::serve(
        listener,
        edgewit::app(Arc::clone(&engine)),
        edgewit::shutdown::signal(),
    )
    .await;
    // Spec §3 D7: commit everything, so the next start replays nothing.
    match tokio::task::spawn_blocking(move || engine.commit_all()).await {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(err)) => {
            tracing::error!("committing indices on shutdown failed: {err}");
            ExitCode::FAILURE
        }
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
}

/// Replays every index's WAL (spec §3 D3). A server that cannot recover its data stops.
async fn recover(engine: Arc<Engine>) {
    let result = tokio::task::spawn_blocking(move || engine.recover()).await;
    match result {
        Ok(Ok(())) => tracing::info!("recovery done"),
        Ok(Err(err)) => {
            eprintln!("edgewit: recovery failed: {err}");
            std::process::exit(1);
        }
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
}

/// Refreshes indices as their `refresh_interval` passes (spec §3 D6).
async fn refresh_scheduler(engine: Arc<Engine>) {
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let engine = Arc::clone(&engine);
        if let Err(panicked) = tokio::task::spawn_blocking(move || engine.refresh_due()).await {
            std::panic::resume_unwind(panicked.into_panic());
        }
    }
}
