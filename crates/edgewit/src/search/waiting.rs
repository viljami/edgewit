//! Searches off the runtime threads that stop once nobody waits for them (ADR 0115): a client that closes its connection
//! drops its request's future, and with it the [`Waiting`] of its search. They run in the node's pool (ADR 0125).

use edgewit_core::{
    aggs,
    error::{ErrorKind, IndexError},
    stop::{self, Signal},
};
use tokio::task::JoinError;

use super::pool::{self, Refused, Slot};
use crate::{
    error::OpenSearchError,
    workload::{
        busy,
        jobs::{self, Started},
    },
};

/// Tells the search to stop when it is dropped.
struct Waiting(Signal);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Runs `search` off the runtime threads, once the node's [`pool`] has room for it, for as long as this future is
/// waited for.
///
/// # Errors
///
/// When `search` panicked.
pub(crate) async fn listening<T: Send + 'static>(
    search: impl FnOnce() -> T + Send + 'static,
) -> Result<T, JoinError> {
    let most = jobs::max_buckets();
    let search = move || aggs::with_max_buckets(most, search);
    let slot = pool::node().wait().await;
    run(slot, Waiting(Signal::default()), search).await
}

/// [`crate::indices::blocking`] for a client's search: it stops when its client leaves, and is refused when too many
/// others wait already.
pub(crate) async fn searching<T: Send + 'static>(
    search: impl FnOnce() -> Result<T, IndexError> + Send + 'static,
) -> Result<T, OpenSearchError> {
    refusable("", search).await?.map_err(OpenSearchError::from)
}

/// Runs `search` in `indices`, a client's or a part of one that another node asks for, unless too many others wait already.
///
/// # Errors
///
/// OpenSearch's 429 when they do, or when the node is too busy for more.
pub(crate) async fn refusable<T: Send + 'static>(
    indices: &str,
    search: impl FnOnce() -> T + Send + 'static,
) -> Result<T, OpenSearchError> {
    busy::refuse_search()?;
    continuing(indices, search).await
}

/// [`refusable`] for what goes on with a search that the node let in before: a busy node does not refuse it.
///
/// # Errors
///
/// OpenSearch's 429 when too many others wait already.
pub(crate) async fn continuing<T: Send + 'static>(
    indices: &str,
    search: impl FnOnce() -> T + Send + 'static,
) -> Result<T, OpenSearchError> {
    let search = crate::opaque_id::carried(crate::security::audit::carried(search));
    jobs::refuse_contended()?;
    let slot = pool::node().enter().await.map_err(|Refused(reason)| {
        OpenSearchError::from(
            IndexError::of(ErrorKind::RejectedExecutionException, reason).on_no_shard(),
        )
    })?;
    let waiting = Waiting(Signal::default());
    let started = jobs::start(&waiting.0, indices);
    let watched = started.as_ref().map(Started::watched);
    let search = move || match started {
        Some(started) => started.run(search),
        None => search(),
    };
    let result = run(slot, waiting, search).await;
    if let Some(watched) = watched {
        watched.check()?;
    }
    result.or_else(|panicked| std::panic::resume_unwind(panicked.into_panic()))
}

/// Runs `search` in its `slot`, which it keeps until it has stopped, also when its client leaves first.
async fn run<T: Send + 'static>(
    slot: Slot,
    waiting: Waiting,
    search: impl FnOnce() -> T + Send + 'static,
) -> Result<T, JoinError> {
    let signal = waiting.0.clone();
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        stop::listening(&signal, search)
    })
    .await
}
