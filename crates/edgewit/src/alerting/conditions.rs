//! What the conditions of triggers, which are scripts, need of the server.

use edgewit_alerting::{
    alert::Alert,
    run::{Found, Outcome, Scripts},
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
};
use tokio::runtime::{Handle, RuntimeFlavor};

use super::run::new_id;
use crate::{error::OpenSearchError, internal::Failed};

/// The id and the version of a monitor that nobody stored, as its scripts and messages see them.
pub(super) const UNKEPT: (&str, u64) = ("", 1);

pub(super) fn scripts(engine: &Engine) -> Scripts {
    Scripts {
        stored: engine.shelf(),
        tell: told,
    }
}

/// `error` as OpenSearch puts it into an alert: the whole of it when a script stopped, and else its reason.
fn told(error: IndexError) -> String {
    if error.kind == ErrorKind::ScriptException {
        let cause = serde_json::Value::Object(OpenSearchError::from(error).cause());
        return format!("{cause:#}");
    }
    error.reason
}

/// What the triggers say to what a monitor found, with `open` alerts. Their scripts may take seconds, so the other work of
/// this thread moves to another one.
///
/// # Errors
///
/// There is no id for a new alert.
pub(super) fn judge(found: &Found<'_>, open: &[Alert]) -> Result<Vec<Outcome>, Failed> {
    let mut without_id = None;
    let mut run = || {
        found.judge(open, &mut || {
            new_id().unwrap_or_else(|failed| {
                without_id = Some(failed);
                String::new()
            })
        })
    };
    let handle = Handle::try_current().ok();
    let can_move = handle.is_some_and(|on| on.runtime_flavor() == RuntimeFlavor::MultiThread);
    let outcomes = if can_move {
        tokio::task::block_in_place(run)
    } else {
        run()
    };
    without_id.map_or(Ok(outcomes), Err)
}

#[cfg(test)]
mod tests;
