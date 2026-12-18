//! SIGTERM and SIGINT ask the sidecar to stop: it finishes the batch in flight, acknowledges what Edgewit
//! acknowledged, and exits 0 (ADR 0030).

use tokio::sync::watch;

/// Tells whether a stop was asked for. Clones share the signal.
#[derive(Debug, Clone)]
pub struct Shutdown(watch::Receiver<bool>);

impl Shutdown {
    /// A shutdown that follows SIGTERM and SIGINT.
    ///
    /// # Panics
    ///
    /// The signal handlers cannot be installed (only outside a tokio runtime).
    #[must_use]
    pub fn on_signals() -> Self {
        let (sender, shutdown) = Self::manual();
        tokio::spawn(async move {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("install the SIGTERM handler");
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            tracing::info!("shutting down");
            let _ = sender.send(true);
        });
        shutdown
    }

    /// A shutdown asked for by sending `true`.
    #[must_use]
    pub fn manual() -> (watch::Sender<bool>, Self) {
        let (sender, receiver) = watch::channel(false);
        (sender, Self(receiver))
    }

    #[must_use]
    pub fn requested(&self) -> bool {
        *self.0.borrow()
    }

    /// Waits until a stop is asked for.
    pub async fn wait(&self) {
        let mut receiver = self.0.clone();
        let _ = receiver.wait_for(|stop| *stop).await;
    }

    /// Sleeps for `duration`, or less when a stop is asked for. Whether a stop was asked for.
    pub async fn sleep(&self, duration: std::time::Duration) -> bool {
        tokio::select! {
            () = tokio::time::sleep(duration) => self.requested(),
            () = self.wait() => true,
        }
    }
}
