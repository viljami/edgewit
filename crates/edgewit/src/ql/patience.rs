//! `plugins.ppl.query.timeout`: how long a statement may take, one of SQL too (ADR 0471).

use std::time::Duration;

use edgewit_core::{
    sql::SqlError,
    units::{nanos_text, time_value},
};

use crate::node::Node;

pub(crate) const SETTING: &str = "plugins.ppl.query.timeout";

/// What `statement` answers, when it does so in the time that `node` gives it. One that takes longer is dropped, which
/// stops its searches and what it computes.
///
/// # Errors
///
/// Those of the statement, and a 504 when the time is over.
pub(crate) async fn within<T>(
    node: &Node,
    statement: impl Future<Output = Result<T, SqlError>>,
) -> Result<T, SqlError> {
    let limit = time_value(SETTING, &node.settings.value(SETTING));
    let Ok(Some(limit)) = limit else {
        return statement.await;
    };
    // The timer starts to count after the first look at the statement, which may be quicker than that.
    if limit.is_zero() {
        return Err(expired(limit));
    }
    let answered = tokio::time::timeout(limit, statement).await;
    answered.unwrap_or_else(|_| Err(expired(limit)))
}

fn expired(limit: Duration) -> SqlError {
    let limit = nanos_text(u64::try_from(limit.as_nanos()).unwrap_or(u64::MAX));
    let reason = format!("Query execution timed out after {limit}");
    SqlError {
        status: 504,
        kind: "OpenSearchTimeoutException".to_owned(),
        details: reason.clone(),
        reason,
    }
}
