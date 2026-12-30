//! The runs of document-level monitors (ADR 0309). The documents that an index got since the last run are those with
//! higher sequence numbers, in each shard. One search with all queries of the monitor finds the ones it is about.

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use axum::{Router, http::Method};
use edgewit_alerting::{
    alert::{Alert, State},
    documents::{
        Documents,
        position::{BEGINNING, Index, Positions, Start},
    },
    limits,
    ppl::Answers,
    run::{Found, Seen, by_query, most_documents},
};
use edgewit_core::{engine::Engine, error::IndexError};
use serde_json::{Value, json};
use tokio::time::timeout;

use super::{
    conditions,
    kept::{self, Lines},
    run::{Came, Run, late, new_id},
};
use crate::{
    internal::{Failed, send},
    security::audit::now_millis,
    security_analytics::{correlate, watch::Held},
    sm_jobs::encode,
};

/// How many documents one search answers.
const PAGE: usize = 1000;

/// How many bytes of documents a run keeps for its messages; the next one goes on behind them.
const MOST_BYTES: usize = 16 * 1024 * 1024;

/// How long a run looks for documents. The next one goes on behind them, so this is shorter than a run may take.
const LOOKS: Duration = Duration::from_secs(15);

/// What a run has seen, and how much more it may.
struct View {
    seen: Vec<Seen>,
    documents: usize,
    bytes: usize,
    until: Instant,
}

impl View {
    fn is_full(&self) -> bool {
        self.documents == 0 || self.bytes == 0 || Instant::now() >= self.until
    }
}

impl Run<'_> {
    /// Runs a monitor over the documents that are new, and answers what `_execute` does. One that is only tried looks at
    /// all documents, from the first.
    ///
    /// # Errors
    ///
    /// Its alerts cannot be read or kept. A search that fails makes an alert instead.
    pub(super) async fn over_documents(&self, input: &Documents, end: i64) -> Result<Came, Failed> {
        let kept = self.id.filter(|_| !self.on.is_dry);
        let part = self.audit();
        let triggers = self.monitor.triggers.iter();
        let triggers: Vec<&str> = triggers.map(|trigger| trigger.id.as_str()).collect();
        let (open, positions) = match kept {
            Some((id, _)) => (
                match part {
                    Some(_) => Vec::new(),
                    None => kept::passing(self.on.api, self.on.shelf, id, &triggers).await?,
                },
                // Nobody knows how far it looked: it goes on with what comes from now on.
                kept::positions(self.on.api, &self.reader(id))
                    .await?
                    .unwrap_or_else(|| Positions::new(now_millis())),
            ),
            None => (Vec::new(), Positions::default()),
        };
        let (id, version) = self.id.unwrap_or(conditions::UNKEPT);
        let execution = self.execution(end)?;
        let looked = match timeout(limits::get().patience, self.see(input, positions)).await {
            Ok(looked) => looked.map_err(|failed| failed.reason),
            Err(_) => Err(late(limits::get().patience)),
        };
        let found = Found {
            cluster: None,
            ppl: Answers::default(),
            scripts: conditions::scripts(self.on.engine),
            monitor: self.monitor,
            id,
            version,
            execution: &execution,
            start: self.monitor.schedule.start_of(end),
            end,
            result: match &looked {
                Ok((seen, _)) => Ok(by_query(input, seen)),
                Err(why) => Err(why.clone()),
            },
            now: now_millis(),
        };
        let mut without_id = None;
        let mut make_id = || {
            new_id().unwrap_or_else(|failed| {
                without_id = Some(failed);
                String::new()
            })
        };
        let mut lines = Lines::on(self.on.shelf);
        let mut outcomes = Vec::new();
        let mut alerts = Vec::new();
        let mut findings = Vec::new();
        match &looked {
            Ok((seen, positions)) => {
                (outcomes, findings) = found.judge_documents(input, seen, &mut make_id);
                lines.findings(&findings, found.now);
                lines.positions(&self.reader(id), positions);
                for outcome in outcomes.iter_mut().filter(|_| part.is_none()) {
                    self.on.tell(outcome).await;
                    outcome.settle();
                    alerts.extend(outcome.alerts.iter().cloned());
                }
                alerts.extend(open.iter().map(|alert| ended(alert, found.now)));
            }
            Err(why) => {
                let failure = open.iter().find(|alert| alert.state == State::Error);
                alerts.push(found.failure(failure, why, &mut make_id));
            }
        }
        if let Some(failed) = without_id {
            return Err(failed);
        }
        let seen = looked.map(|(seen, _)| seen).unwrap_or_default();
        let places = seen.into_iter().map(|seen| (seen.index, seen.id));
        let mut came = Came {
            answer: Value::Null,
            alerts: Vec::new(),
            found: places.collect(),
        };
        if let Some(part) = part {
            came.alerts = self.note(part, &mut outcomes, lines, found.now).await?;
        } else if kept.is_some() {
            self.on.node.alerting.has_run(id, found.now);
            lines.alerts(&open, &alerts, found.now)?;
            lines.write(self.on.api, self.on.engine).await?;
            if self.rules.is_some() {
                correlate::run(self.on, &findings).await;
            }
        }
        came.answer = found.answer(&outcomes);
        Ok(came)
    }

    /// The documents behind `positions` that match a query, and how far that is.
    async fn see(
        &self,
        input: &Documents,
        mut positions: Positions,
    ) -> Result<(Vec<Seen>, Positions), Failed> {
        let indices = indices(self.on.engine, &input.indices)?;
        let mut view = View {
            seen: Vec::new(),
            documents: most_documents(self.monitor.triggers.len()),
            bytes: MOST_BYTES,
            until: Instant::now() + LOOKS,
        };
        for (name, index) in &indices {
            let ends = ends(self.on.api, index).await?;
            let mut reached = match positions.start(index) {
                Start::After(reached) => reached,
                Start::Now => ends.clone(),
            };
            for (shard, (from, to)) in reached.iter_mut().zip(ends).enumerate() {
                if *from < to {
                    *from = self
                        .see_shard(input, (name, index, shard), (*from, to), &mut view)
                        .await?;
                }
            }
            positions.set(index, reached);
        }
        let there: Vec<Index> = indices.into_iter().map(|(_, index)| index).collect();
        positions.finish(now_millis(), &there);
        Ok((view.seen, positions))
    }

    /// Looks through the documents of a shard with the sequence numbers behind `from` up to `to`, as the monitor's user,
    /// and answers how far it came.
    async fn see_shard(
        &self,
        input: &Documents,
        (name, index, shard): (&str, &Index, usize),
        (mut from, to): (i64, i64),
        view: &mut View,
    ) -> Result<i64, Failed> {
        if input.queries.is_empty() {
            return Ok(to);
        }
        let path = format!(
            "/{}/_search?preference=_shards:{shard}&allow_partial_search_results=false",
            encode(name)
        );
        let shows_documents = self.monitor.shows_documents();
        let mut filter = vec![json!({"term": {"_index": index.name}})];
        let held = self
            .rules
            .map(|rules| Held::new(rules, self.on.engine, &index.name));
        if held.is_none() {
            filter.push(input.query());
        }
        filter.extend(self.only());
        while !view.is_full() {
            // Most documents are like no rule.
            let size = if held.is_some() {
                PAGE
            } else {
                PAGE.min(view.documents)
            };
            let body = json!({
                "size": size,
                "query": {"bool": {
                    "filter": filter,
                    "must": {"range": {"_seq_no": {"gt": from, "lte": to}}},
                }},
                "sort": [{"_seq_no": "asc"}],
                "track_total_hits": false,
                "seq_no_primary_term": true,
                "version": true,
                "_source": shows_documents || held.is_some(),
            });
            let mut answer = self.ask(Method::POST, &path, Some(&body)).await?;
            let Value::Array(hits) = answer["hits"]["hits"].take() else {
                return Err(Failed::without_answer("the search has no hits"));
            };
            let is_last = hits.len() < size;
            for mut hit in hits {
                from = hit["_seq_no"].as_i64().unwrap_or(to);
                let queries = match &held {
                    None => matched(&hit),
                    Some(held) => {
                        // Many rules take a while, and others wait for this thread.
                        tokio::task::yield_now().await;
                        held.matched(&hit["_source"])
                    }
                };
                if queries.is_empty() {
                    continue;
                }
                if !shows_documents {
                    hit["_source"] = Value::Null;
                }
                view.documents -= 1;
                let source = &hit["_source"];
                if !source.is_null() {
                    view.bytes = view.bytes.saturating_sub(source.to_string().len());
                }
                view.seen.push(seen(hit, &index.name, queries));
                if view.is_full() {
                    return Ok(from);
                }
            }
            if is_last {
                return Ok(to);
            }
        }
        Ok(from)
    }
}

/// `alert` once its reason is gone: a failure that is over, or a trigger that is.
fn ended(alert: &Alert, now: i64) -> Alert {
    let mut alert = alert.clone();
    let state = if alert.state == State::Error && alert.trigger_id.is_empty() {
        State::Completed
    } else {
        State::Deleted
    };
    alert.ends(state, now);
    alert
}

/// The places of the queries that a hit matches.
fn matched(hit: &Value) -> Vec<usize> {
    let queries = hit["matched_queries"].as_array().into_iter().flatten();
    let queries = queries.filter_map(|name| name.as_str()?.parse().ok());
    let mut queries: Vec<usize> = queries.collect();
    queries.sort_unstable();
    queries
}

/// The document of a hit that matches `queries`.
fn seen(mut hit: Value, index: &str, queries: Vec<usize>) -> Seen {
    let mut sample = json!({"_index": index, "found": true});
    for field in ["_id", "_seq_no", "_primary_term", "_version", "_source"] {
        sample[field] = hit[field].take();
    }
    Seen {
        index: index.to_owned(),
        id: sample["_id"].as_str().unwrap_or_default().to_owned(),
        queries,
        sample,
    }
}

/// The indices behind `names`, each with the name that it is searched by. Names that are not there are passed over, as in
/// OpenSearch, unless none is.
fn indices<'a>(engine: &Engine, names: &'a [String]) -> Result<Vec<(&'a str, Index)>, Failed> {
    let mut known = BTreeSet::new();
    let mut found = Vec::new();
    let mut missing: Option<IndexError> = None;
    for name in names {
        let resolved = match engine.catalog().resolve(name) {
            Ok(resolved) => resolved,
            Err(err) => {
                missing.get_or_insert(err);
                continue;
            }
        };
        for index in resolved {
            let Some(meta) = engine.catalog().get(&index) else {
                continue;
            };
            if known.insert(index) {
                let index = Index {
                    name: meta.name,
                    uuid: meta.uuid,
                    created: i64::try_from(meta.creation_date).unwrap_or(i64::MAX),
                    shards: usize::try_from(meta.settings.number_of_shards).unwrap_or(1),
                };
                found.push((name.as_str(), index));
            }
        }
    }
    match missing {
        Some(err) if found.is_empty() => Err(Failed {
            status: 404,
            reason: err.reason,
        }),
        _ => Ok(found),
    }
}

/// The highest sequence number of the documents in each shard of `index`.
async fn ends(api: &Router, index: &Index) -> Result<Vec<i64>, Failed> {
    let body = json!({"size": 1, "sort": [{"_seq_no": "desc"}], "_source": false, "track_total_hits": false});
    let mut ends = Vec::with_capacity(index.shards);
    for shard in 0..index.shards {
        let path = format!(
            "/{}/_search?preference=_shards:{shard}&allow_partial_search_results=false",
            encode(&index.name)
        );
        let answer = send(api.clone(), Method::POST, &path, Some(&body)).await?;
        let last = answer["hits"]["hits"][0]["sort"][0].as_i64();
        ends.push(last.unwrap_or(BEGINNING));
    }
    Ok(ends)
}

/// Sets the positions of the monitor `id` in the indices of `names` that it has not looked at yet: it tells about what
/// comes from now on.
///
/// # Errors
///
/// An index cannot be searched, or the positions not be kept.
pub(super) async fn begin(
    api: &Router,
    engine: &Engine,
    id: &str,
    names: &[String],
) -> Result<(), Failed> {
    let kept = kept::positions(api, id).await?;
    let mut positions = kept.unwrap_or_else(|| Positions::new(now_millis()));
    for (_, index) in indices(engine, names)? {
        if !positions.knows(&index) {
            let ends = ends(api, &index).await?;
            positions.set(&index, ends);
        }
    }
    let mut lines = Lines::default();
    lines.positions(id, &positions);
    lines.write(api, engine).await
}

#[cfg(test)]
mod tests;
