//! The process signals that start a graceful shutdown (spec §2 C8). Knows nothing about HTTP.

use tokio::signal::unix::{SignalKind, signal as unix_signal};

/// Resolves on the first SIGTERM (`docker stop`) or SIGINT (Ctrl-C), and logs `shutting down`.
///
/// # Panics
///
/// If a signal handler cannot be installed, which only happens when the runtime has no signal driver.
pub async fn signal() {
    let mut terminate = unix_signal(SignalKind::terminate()).expect("install SIGTERM handler");
    let mut interrupt = unix_signal(SignalKind::interrupt()).expect("install SIGINT handler");
    tokio::select! {
        _ = terminate.recv() => {},
        _ = interrupt.recv() => {},
    }
    tracing::info!("shutting down");
}
