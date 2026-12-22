//! Searches off the runtime threads that stop once nobody waits for them (ADR 0115): a client that closes its connection
//! drops its request's future, and with it the [`Waiting`] of its search.

use edgewit_core::{
    error::IndexError,
    stop::{self, Signal},
};
use tokio::task::JoinError;

use crate::error::OpenSearchError;

/// Tells the search to stop when it is dropped.
struct Waiting(Signal);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Runs `search` off the runtime threads for as long as this future is waited for.
///
/// # Errors
///
/// When `search` panicked.
pub(crate) async fn listening<T: Send + 'static>(
    search: impl FnOnce() -> T + Send + 'static,
) -> Result<T, JoinError> {
    let waiting = Waiting(Signal::default());
    let signal = waiting.0.clone();
    tokio::task::spawn_blocking(move || stop::listening(&signal, search)).await
}

/// [`crate::indices::blocking`] for a search: it stops when its client leaves.
pub(crate) async fn searching<T: Send + 'static>(
    search: impl FnOnce() -> Result<T, IndexError> + Send + 'static,
) -> Result<T, OpenSearchError> {
    match listening(crate::security::audit::carried(search)).await {
        Ok(result) => result.map_err(OpenSearchError::from),
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
}
