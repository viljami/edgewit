//! The process signals that start a graceful shutdown (spec §2 C8), and what background tasks do in one. Knows nothing
//! about HTTP.

use tokio::{
    signal::unix::{SignalKind, signal as unix_signal},
    task::JoinError,
};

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

/// What a background task does when its blocking part `failed`: its panic goes on here. A part that was cancelled did not
/// panic: the runtime is shutting down, and drops this task while it waits here. To take that for a panic aborted the
/// server when it was about to stop.
///
/// Only for a task of its own: a thread that blocks on this would never end.
pub async fn resume(failed: JoinError) -> ! {
    if let Ok(panic) = failed.try_into_panic() {
        std::panic::resume_unwind(panic);
    }
    loop {
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests;
