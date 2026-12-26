//! What has run out in one container: a dry run counts it, a real one removes it. Both ask for the same memories.

use std::collections::HashSet;

use axum::http::Method;
use edgewit_agent_memory::{
    config::Config,
    expiry::{self, BASELINE, PAGE, Step},
    kind::Kind,
    report::{From, Gone, Report},
    retention::{Defaults, POLICY},
};
use serde_json::{Map, Value, json};

use super::super::{Containers, Opened, now};
use crate::{cluster_settings::Store, internal::Failed, ml::settings, sm_jobs::encode};

/// What the cluster settings say about memories that run out.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    pub is_on: bool,
    pub hours: i64,
    pub rest: u64,
    defaults: Defaults,
    words: i64,
    orphans: i64,
}

impl Limits {
    pub fn of(store: &Store) -> Self {
        let number = |name| store.value(name).parse().unwrap_or_default();
        Self {
            is_on: store.is_on(settings::RETENTION),
            hours: number(settings::RETENTION_HOURS),
            rest: number(settings::RETENTION_REST).unsigned_abs(),
            defaults: Defaults {
                session_days: number(settings::SESSION_DAYS),
                sessions: number(settings::MOST_SESSIONS),
                facts: number(settings::MOST_FACTS),
                history: number(settings::MOST_HISTORY),
            },
            words: number(settings::WORDS_DAYS),
            orphans: number(settings::ORPHAN_DAYS),
        }
    }

    /// The limits for a container without rules of its own.
    pub fn defaults(&self) -> Defaults {
        self.defaults
    }
}

/// A look at one container.
pub(super) struct Sweep<'a> {
    pub containers: &'a Containers,
    pub limits: Limits,
    /// Whether it only counts.
    pub dry: bool,
    pub now: i64,
    id: &'a str,
    config: &'a Config,
    /// When its conversations were first compared with what was said.
    baseline: Option<i64>,
}

impl<'a> Sweep<'a> {
    /// A look at `container`, which only counts.
    pub fn dry(containers: &'a Containers, container: &'a Opened, limits: Limits) -> Self {
        Self {
            containers,
            limits,
            dry: true,
            now: now(),
            id: &container.id,
            config: &container.config,
            baseline: expiry::time(&container.document[BASELINE]),
        }
    }

    /// What has run out.
    pub async fn go(&self) -> Result<Report, Failed> {
        let Limits {
            defaults, words, ..
        } = self.limits;
        let mut report = Report::new(self.id, &self.config.retention, defaults, words, self.now);
        if !self.limits.is_on {
            report.warn("retention is disabled cluster-wide (plugins.ml_commons.memory.retention_enabled=false); the scheduled job will not run, so nothing would be deleted");
            return Ok(report);
        }
        if report.from == From::Nobody {
            report.warn("container has no retention policy and no cluster defaults apply; nothing would be deleted");
        }
        for kind in [Kind::Sessions, Kind::LongTerm, Kind::History] {
            self.memories(kind, &mut report).await?;
        }
        if self.config.no_sessions && words > 0 {
            let old = expiry::old_words(self.id, expiry::ago(self.now, words));
            report.words.ttl = self.remove(Kind::Working, &old).await?;
        }
        if report.policy.has_rules() && !self.config.no_sessions {
            self.orphans(&mut report).await?;
        }
        Ok(report)
    }

    /// The memories of `kind` that its rule is about.
    async fn memories(&self, kind: Kind, report: &mut Report) -> Result<(), Failed> {
        let rule = report.policy.rule(kind).cloned();
        let (Some(rule), Some(index)) = (rule, self.config.index(kind)) else {
            return Ok(());
        };
        if kind == Kind::History && rule.count().is_none() {
            return Ok(());
        }
        let mut gone = Gone::default();
        for step in expiry::steps(kind, &rule, self.id, self.now) {
            *gone.of(step.reason) = self.step(kind, &index, &step, report).await?;
        }
        report.gone.push((kind, gone));
        if !self.dry {
            return Ok(());
        }
        if let Some(count) = rule.count() {
            let pinned = self.count(&index, &expiry::pinned(self.id)).await?;
            report.check_pinned(kind, pinned, count);
        }
        if let Some(spared) = expiry::spared(kind, &rule, self.id, self.now) {
            report.spared += self.count(&index, &spared).await?;
        }
        Ok(())
    }

    /// Goes through the oldest memories that `step` is about until as many are left as may stay: how many went. How many there
    /// are and which are the oldest comes from one search, so nothing that is added or removed meanwhile costs more.
    async fn step(
        &self,
        kind: Kind,
        index: &str,
        step: &Step,
        report: &mut Report,
    ) -> Result<u64, Failed> {
        let is_session = kind == Kind::Sessions;
        let size = if self.dry && !is_session { 0 } else { PAGE };
        let (mut gone, mut left, mut after) = (0, None, None);
        loop {
            let found = self
                .search(index, &step.oldest(size, after.as_ref()))
                .await?;
            let total = found["hits"]["total"]["value"].as_u64().unwrap_or_default();
            let more = left.unwrap_or_else(|| total.saturating_sub(step.keep));
            if size == 0 {
                return Ok(more);
            }
            let hits = found["hits"]["hits"].as_array().into_iter().flatten();
            let hits: Vec<&Value> = hits
                .take(usize::try_from(more).unwrap_or(usize::MAX))
                .collect();
            let Some(last) = hits.last() else {
                return Ok(gone);
            };
            let ids: Vec<String> = hits.iter().filter_map(|hit| id(hit)).collect();
            if is_session {
                // What was said goes first: nobody finds it without its conversation.
                let words = expiry::words(self.id, &ids);
                report.words.cascade += self.remove(Kind::Working, &words).await?;
            }
            if self.dry {
                let seen = ids.len() as u64;
                gone += seen;
                left = Some(more - seen);
                after = Some(last["sort"].clone());
                continue;
            }
            let removed = self.remove(kind, &step.only(&ids)).await?;
            if removed == 0 {
                return Err(Failed::without_answer(format!(
                    "none of {} {kind} memories could be removed",
                    ids.len()
                )));
            }
            gone += removed;
        }
    }

    /// What was said in conversations that are gone. A container is first left alone for as long as such words may stay.
    async fn orphans(&self, report: &mut Report) -> Result<(), Failed> {
        let (Some(words), Some(sessions)) = (
            self.config.index(Kind::Working),
            self.config.index(Kind::Sessions),
        ) else {
            return Ok(());
        };
        if !self.has(&words).await || !self.has(&sessions).await {
            return Ok(());
        }
        let cutoff = expiry::ago(self.now, self.limits.orphans);
        let Some(baseline) = self.baseline else {
            report.warn("orphan sweep has not yet observed this container (no baseline); orphaned working memory would be deferred one orphan_ttl_days window before any deletion");
            return Ok(());
        };
        if baseline > cutoff {
            report.warn("orphan sweep is within its first-observation grace window for this container; orphaned working memory would not be deleted until the window elapses");
            return Ok(());
        }
        let mut after = None;
        loop {
            let search = expiry::conversations(self.id, cutoff, after.as_ref());
            let found = self.search(&words, &search).await?;
            let sessions_said = &found["aggregations"]["sessions"];
            let buckets = sessions_said["buckets"].as_array().into_iter().flatten();
            let said = buckets.filter_map(|bucket| bucket["key"]["session_id"].as_str());
            let said: Vec<String> = said.map(str::to_owned).collect();
            if said.is_empty() {
                break;
            }
            let there = self.there(&sessions, &said).await?;
            let lost: Vec<_> = said.into_iter().filter(|id| !there.contains(id)).collect();
            if !lost.is_empty() {
                let words = expiry::orphans(self.id, &lost, cutoff);
                report.words.orphan += self.remove(Kind::Working, &words).await?;
            }
            after = sessions_said.get("after_key").cloned();
            if after.is_none() {
                break;
            }
        }
        let strays = expiry::strays(self.id, cutoff);
        report.words.orphan += self.remove(Kind::Working, &strays).await?;
        Ok(())
    }

    /// Those of the conversations `ids` that `index` has, whichever container began them.
    async fn there(&self, index: &str, ids: &[String]) -> Result<HashSet<String>, Failed> {
        let search =
            json!({"query": {"ids": {"values": ids}}, "size": ids.len(), "_source": false});
        let found = self.search(index, &search).await?;
        let hits = found["hits"]["hits"].as_array().into_iter().flatten();
        Ok(hits.filter_map(id).collect())
    }

    async fn has(&self, index: &str) -> bool {
        let path = format!("/{index}");
        self.containers
            .ask(true, (Method::HEAD, &path), None)
            .await
            .is_ok()
    }

    /// Searches `index`, which finds nothing if it is not there. An answer that lacks a part would remove the wrong memories.
    async fn search(&self, index: &str, body: &Value) -> Result<Value, Failed> {
        let path =
            format!("/{index}/_search?ignore_unavailable=true&allow_partial_search_results=false");
        self.containers
            .ask(true, (Method::POST, &path), Some(body))
            .await
    }

    async fn count(&self, index: &str, query: &Value) -> Result<u64, Failed> {
        let search = json!({"query": query, "size": 0, "track_total_hits": true});
        let found = self.search(index, &search).await?;
        Ok(found["hits"]["total"]["value"].as_u64().unwrap_or_default())
    }

    /// Removes the memories of `kind` that `query` finds, or counts them: how many they are.
    async fn remove(&self, kind: Kind, query: &Value) -> Result<u64, Failed> {
        let Some(index) = self.config.index(kind) else {
            return Ok(0);
        };
        if self.dry {
            return self.count(&index, query).await;
        }
        let path = format!("/{index}/_delete_by_query?conflicts=proceed&refresh=true");
        let body = json!({"query": query});
        let request = (Method::POST, path.as_str());
        match self.containers.ask(true, request, Some(&body)).await {
            Ok(gone) => Ok(gone["deleted"].as_u64().unwrap_or_default()),
            // The index is gone.
            Err(failed) if failed.status == 404 => Ok(0),
            Err(failed) => Err(failed),
        }
    }
}

fn id(hit: &Value) -> Option<String> {
    hit["_id"].as_str().map(str::to_owned)
}

/// Notes in the container `hit` what a first run has to: the rules of the cluster, if it has none of its own, and that its
/// conversations are compared with what was said from now on. `None` if somebody changed it meanwhile; the next run looks again.
pub(super) async fn noted(
    containers: &Containers,
    mut opened: Opened,
    hit: &Value,
    limits: Limits,
    now: i64,
) -> Result<Option<Opened>, Failed> {
    let config = &mut opened.config;
    let mut part = Map::new();
    if !config.retention.has_rules() && config.retention.show().is_none() {
        config.retention = limits.defaults().policy();
        if let Some(policy) = config.retention.show() {
            part.insert("configuration".to_owned(), json!({POLICY: policy}));
        }
    }
    let is_new = opened.document.get(BASELINE).is_none();
    if is_new && config.retention.has_rules() && !config.no_sessions {
        part.insert(BASELINE.to_owned(), now.into());
        opened.document[BASELINE] = now.into();
    }
    if part.is_empty() {
        return Ok(Some(opened));
    }
    let path = format!(
        "/{}/_update/{}?refresh=true&if_seq_no={}&if_primary_term={}",
        super::super::index::CONTAINERS,
        encode(&opened.id),
        hit["_seq_no"],
        hit["_primary_term"]
    );
    let part = json!({"doc": part});
    match containers
        .ask(true, (Method::POST, &path), Some(&part))
        .await
    {
        Ok(_) => Ok(Some(opened)),
        Err(failed) if matches!(failed.status, 404 | 409) => Ok(None),
        Err(failed) => Err(failed),
    }
}
