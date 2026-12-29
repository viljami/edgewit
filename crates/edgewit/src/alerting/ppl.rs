//! What a monitor asks with PPL (ADR 0459): its queries when it runs, and whether they can be asked when it is written.

use axum::http::Method;
use edgewit_alerting::{
    Refusal,
    limits::{self, Limits},
    monitor::{Input, Monitor},
    ppl::{self, Answers, Condition, Rows},
    trigger::When,
};
use edgewit_security::user::User;
use serde_json::{Value, json};
use tokio::time::timeout;

use super::{
    monitors::refused,
    run::{Run, late},
};
use crate::{
    error::OpenSearchError,
    internal::{as_user, send_with},
    state::AppState,
};

impl Run<'_> {
    /// What the monitor finds for the time from `start` to `end`: the answer to its search, or that to its PPL query.
    pub(super) async fn results(&self, start: i64, end: i64) -> (Result<Value, String>, Answers) {
        if let Some(Input::Ppl { query }) = &self.monitor.input {
            return match self.over_rows(query).await {
                Ok(answers) => (Ok(Value::Null), answers),
                Err(why) => (Err(why), Answers::default()),
            };
        }
        let patience = limits::get().patience;
        let found = match timeout(patience, self.look(start, end)).await {
            Ok(found) => found.map_err(|failed| failed.reason),
            Err(_) => Err(late(patience)),
        };
        (found, Answers::default())
    }

    /// What `query` finds for each trigger. An error of the monitor's own query is its own, those of the triggers are
    /// theirs.
    async fn over_rows(&self, query: &str) -> Result<Answers, String> {
        let limits = limits::get();
        let mut answers = Answers::default();
        let mut counts = false;
        for trigger in &self.monitor.triggers {
            match &trigger.when {
                When::Ppl(Condition::Custom(condition)) => {
                    let query = ppl::narrowed(query, condition, limits.ppl_rows);
                    let found = self.rows(&query, &limits).await;
                    answers.narrowed.insert(trigger.id.clone(), found);
                }
                _ => counts = true,
            }
        }
        answers.all = Some(if counts {
            self.rows(&ppl::limited(query, limits.ppl_rows), &limits)
                .await?
        } else {
            Rows::default()
        });
        Ok(answers)
    }

    async fn rows(&self, query: &str, limits: &Limits) -> Result<Rows, String> {
        let body = json!({"query": query});
        let asked = self.ask(Method::POST, "/_plugins/_ppl", Some(&body));
        match timeout(limits.ppl_patience, asked).await {
            Ok(Ok(answer)) => Ok(Rows::read(&answer, limits.ppl_shown)),
            Ok(Err(failed)) => Err(failed.reason),
            Err(_) => Err(late(limits.ppl_patience)),
        }
    }
}

/// Refuses a monitor of `user` with a query that cannot be asked.
pub(super) async fn check(
    state: &AppState,
    monitor: &Monitor,
    user: Option<&User>,
) -> Result<(), OpenSearchError> {
    let Some(Input::Ppl { query }) = &monitor.input else {
        return Ok(());
    };
    state.engine.check_since("a ppl_monitor", ppl::SINCE)?;
    let queries =
        ppl::queries(query, &monitor.triggers, limits::get().ppl_rows).map_err(refused)?;
    let api = state.node.alerting.api()?;
    for query in queries {
        let (api, extensions) = as_user(&state.node, &api, user, "monitor")
            .map_err(|failed| refused(Refusal::status(failed.status, failed.reason)))?;
        let (path, body) = ("/_plugins/_ppl/_explain", json!({"query": query}));
        let answer = send_with(api, Method::POST, path, Some(&body), extensions).await;
        answer.map_err(|failed| {
            let reason = format!("PPL Query validation failed: {}", failed.reason);
            refused(Refusal::bad(reason))
        })?;
    }
    Ok(())
}
