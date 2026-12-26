//! Memories that run out (ADR 0370): `_retention/_dry_run` says what would go, and `_retention/_execute` removes it from all
//! containers now, which [`job`] does by itself every so often.

pub mod job;
mod sweep;

use std::sync::Arc;

use axum::http::Method;
use edgewit_agent_memory::{
    access::{may_use, usable},
    config::Config,
    container, index,
    retention::{POLICY, Policy, disabled},
};
use edgewit_ml::Refusal;
use serde_json::{Value, json};

use self::sweep::{Limits, Sweep};
use super::{Answer, Ask, Containers, Opened};
use crate::{error::OpenSearchError, internal::Failed, ml::settings, node::Node, render};

/// How many containers a dry run of all looks at.
const MOST: usize = 1000;

/// How many containers are read together.
const PAGE: usize = 100;

/// Refuses the rules in the configuration of the container `body` while the cluster has all memories stay.
pub(super) fn check(node: &Node, body: &Value) -> Result<(), Refusal> {
    let fields = body.get("configuration").and_then(Value::as_object);
    let has_rules = match fields {
        Some(fields) => Policy::read(fields)?.has_rules(),
        None => false,
    };
    if has_rules && !node.settings.is_on(settings::RETENTION) {
        return Err(disabled(POLICY));
    }
    Ok(())
}

/// Gives a new container the rules of the cluster, unless it has its own or wants none.
pub(super) fn complete(node: &Node, config: &mut Config) {
    let limits = Limits::of(&node.settings);
    if limits.is_on && config.retention == Policy::Unset {
        config.retention = limits.defaults().policy();
    }
}

/// The containers for which `filter` holds, by their ids, after the one that ended with `after`.
async fn page(
    containers: &Containers,
    filter: Option<&Value>,
    after: Option<&Value>,
) -> Result<Vec<Value>, Failed> {
    let mut search = json!({
        "query": filter.cloned().unwrap_or_else(|| json!({"match_all": {}})),
        "size": PAGE, "sort": [{"_id": "asc"}], "seq_no_primary_term": true,
    });
    if let Some(after) = after {
        search["search_after"] = after.clone();
    }
    let path = format!("/{}/_search?ignore_unavailable=true", index::CONTAINERS);
    let mut found = containers
        .ask(true, (Method::POST, &path), Some(&search))
        .await?;
    let hits = found.pointer_mut("/hits/hits").map(Value::take);
    Ok(match hits {
        Some(Value::Array(hits)) => hits,
        _ => Vec::new(),
    })
}

/// The container that a search found.
fn opened(hit: &Value) -> Result<Opened, Refusal> {
    let document = hit["_source"].clone();
    Ok(Opened {
        id: hit["_id"].as_str().unwrap_or_default().to_owned(),
        config: container::config(&document)?,
        document,
    })
}

/// Handles `POST /_plugins/_ml/memory_containers/_retention/_execute`: removes what has run out from all containers, after the
/// answer.
///
/// # Errors
///
/// 400 with a body, 403 for anybody but an administrator.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/_retention/_execute",
    responses(
        (status = 200, description = "Whether a run began: `triggered`, or the `status` `already_running` or `retention_disabled`."),
        (status = 400, description = "The request has a body."),
        (status = 403, description = "The sender is no administrator.")
    )
)]
pub async fn execute(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let refused = |refusal: Refusal| OpenSearchError::from(refusal);
    if !ask.body.is_empty() {
        let reason = "_execute does not accept a request body; it always runs cluster-wide.";
        return Err(refused(Refusal::status(400, reason)).into());
    }
    if containers
        .user
        .as_ref()
        .is_some_and(|user| !user.is_admin())
    {
        let reason =
            "Only administrators (all_access) may trigger the memory retention job on demand.";
        return Err(refused(Refusal::status(403, reason)).into());
    }
    let node = &containers.node;
    let turn = Arc::clone(&node.ml.sweeping).try_lock_owned();
    let (status, message) = if !node.settings.is_on(settings::RETENTION) {
        (
            "retention_disabled",
            "Memory retention is disabled (plugins.ml_commons.memory.retention_enabled=false); nothing was triggered.",
        )
    } else if let Ok(turn) = turn {
        tokio::spawn(async move {
            if let Err(failed) = job::run(&containers, turn).await {
                tracing::warn!(
                    "the memories that ran out are still there: {}",
                    failed.reason
                );
            }
        });
        (
            "triggered",
            "Memory retention job triggered. Deletions run asynchronously per configured retention policy.",
        )
    } else {
        (
            "already_running",
            "Memory retention job is already in progress; this invocation was skipped to avoid double-running.",
        )
    };
    let began = status == "triggered";
    let answer =
        json!({"acknowledged": began, "triggered": began, "status": status, "message": message});
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_ml/memory_containers/{id}/_retention/_dry_run`: what a run would remove from the container.
///
/// # Errors
///
/// 404 without it, 403 when it is for others.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/{id}/_retention/_dry_run",
    params(("id" = String, Path, description = "The container.")),
    responses(
        (status = 200, description = "Which rules hold, how many memories would go for which, and `warnings`."),
        (status = 403, description = "It is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn dry_run(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let found = containers.seen(ask.part("id")).await?;
    let limits = Limits::of(&containers.node.settings);
    let report = Sweep::dry(&containers, &found, limits).go().await;
    let report = report.map_err(OpenSearchError::from)?;
    Ok(render::json(&report.show(), pretty))
}

/// Handles `POST /_plugins/_ml/memory_containers/_retention/_dry_run`: what a run would remove from each container that the
/// sender may use, at most 1000 of them.
///
/// # Errors
///
/// The containers cannot be read.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/_retention/_dry_run",
    responses((status = 200, description = "The `results` for each container, as for one."))
)]
pub async fn dry_run_all(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let limits = Limits::of(&containers.node.settings);
    let user = containers.user.as_ref();
    let own = usable(user);
    let (mut results, mut skipped, mut after) = (Vec::new(), 0, None);
    let is_cut = 'all: loop {
        let hits = page(&containers, own.as_ref(), after.as_ref()).await;
        let hits = hits.map_err(OpenSearchError::from)?;
        let Some(last) = hits.last() else {
            break false;
        };
        after = Some(last["sort"].clone());
        for hit in hits.iter().filter(|hit| may_use(user, &hit["_source"])) {
            if results.len() == MOST {
                break 'all true;
            }
            let report = match opened(hit) {
                Ok(opened) => Sweep::dry(&containers, &opened, limits).go().await.ok(),
                Err(_) => None,
            };
            match report {
                Some(report) => results.push(report.show()),
                None => skipped += 1,
            }
        }
    };
    let mut answer = json!({"skipped_count": skipped, "truncated": is_cut});
    if is_cut {
        let warning = format!(
            "Cluster-wide retention dry-run evaluated the first {MOST} memory containers; additional containers were not evaluated. Narrow the scope or run per-container dry-runs."
        );
        answer["warning"] = warning.into();
    }
    answer["results"] = results.into();
    Ok(render::json(&answer, pretty))
}
