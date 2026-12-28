//! Query insights (ADR 0412): the searches that took longest, or used the most processor time or memory, in this window of
//! time and the one before. Each node keeps those that it was asked for ([`Insights`]), in memory; [`api`] shows them all.
//! <https://docs.opensearch.org/3.10/observing-your-data/query-insights/top-n-queries/>

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use axum::{body::Bytes, http::Method};
use edgewit_core::search::{now, profile::Profile, request::SearchRequest};
use serde_json::Value;
use utoipa_axum::{router::OpenApiRouter, routes};

pub mod api;
pub(crate) mod between;
pub(crate) mod cost;
mod finished;
pub mod health;
pub mod live;
pub mod options;
pub(crate) mod record;
pub mod settings;
pub(crate) mod slow;
mod top;

use self::{
    cost::Usage,
    finished::Finished,
    record::{Metric, Record, Who},
    settings::Limits,
    top::Top,
};
use crate::{cluster_settings::Store, documented, state::AppState};

/// `_insights`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::GET], routes!(api::all)))
        .routes(documented(&[Method::GET], routes!(api::on_node)))
        .routes(documented(&[Method::GET], routes!(live::queries)))
        .routes(documented(&[Method::GET], routes!(health::stats)))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(options::all, options::put),
        ))
        .routes(documented(&[Method::GET], routes!(options::of_metric)))
}

/// Epoch milliseconds.
fn clock() -> u64 {
    u64::try_from(now()).unwrap_or_default()
}

/// What a search asks, and when it started.
pub(crate) struct Asked {
    /// The indices as the request names them; empty for all.
    pub indices: String,
    source: Bytes,
    /// How long its scroll is kept, if it opens one.
    scroll: Option<String>,
    dfs: bool,
    /// Whether it wants its own times, which make it slower: it does not count.
    is_profiled: bool,
    at: u64,
    since: Instant,
}

impl Asked {
    /// A search of `indices` for `parsed`, which was sent as `source`, that starts now.
    pub(crate) fn new(indices: &str, parsed: &SearchRequest, source: &Bytes) -> Self {
        Self {
            dfs: parsed.dfs,
            is_profiled: parsed.profile != Profile::No,
            ..Self::count(indices, source)
        }
    }

    /// A count in `indices`, which was sent as `source`, that starts now.
    pub(crate) fn count(indices: &str, source: &Bytes) -> Self {
        Self {
            indices: indices.to_owned(),
            source: source.clone(),
            scroll: None,
            dfs: false,
            is_profiled: false,
            at: clock(),
            since: Instant::now(),
        }
    }
}

impl Asked {
    /// A search that opens a scroll, which is kept for `keep`.
    pub(crate) fn scrolled(self, keep: Option<&str>) -> Self {
        Self {
            scroll: keep.map(str::to_owned),
            ..self
        }
    }

    /// The request body, without the spaces that it was sent with.
    fn source(&self) -> String {
        let source = serde_json::from_slice::<Value>(&self.source);
        source.map_or_else(|_| "{}".to_owned(), |source| source.to_string())
    }

    fn search_type(&self) -> &'static str {
        if self.dfs {
            "DFS_QUERY_THEN_FETCH"
        } else {
            "QUERY_THEN_FETCH"
        }
    }

    /// The search as OpenSearch describes its task.
    pub(crate) fn description(&self) -> String {
        let kind = self.search_type();
        let scroll = self.scroll.as_ref();
        let scroll = scroll.map_or_else(String::new, |keep| format!("scroll[{keep}], "));
        format!(
            "indices[{}], search_type[{kind}], {scroll}source[{}]",
            self.indices,
            self.source()
        )
    }
}

/// How a search ended.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Ended<'a> {
    Answered(&'a Value),
    Failed,
    /// Somebody stopped it.
    Cancelled,
}

impl<'a> Ended<'a> {
    fn answer(self) -> Option<&'a Value> {
        match self {
            Self::Answered(answer) => Some(answer),
            Self::Failed | Self::Cancelled => None,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Answered(_) => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// The top searches of a node, for each metric, and those that ended lately.
#[derive(Debug, Default)]
pub struct Insights {
    tops: Mutex<[Top; Metric::ALL.len()]>,
    finished: Finished,
}

impl Insights {
    /// Notes the search `asked` of `who` with its task, which cost `usages`, if it is among the top ones or somebody follows the
    /// searches that end. One that failed before any node searched does not count. The slow log tells of it if it was slow.
    pub(crate) fn note(
        &self,
        settings: &Store,
        (asked, task): (&Asked, Option<&str>),
        who: impl FnOnce() -> Who,
        (usages, ended): (Vec<Usage>, Ended<'_>),
    ) {
        if let Ended::Answered(answer) = ended {
            slow::log(asked, answer);
        }
        if asked.is_profiled || (usages.is_empty() && matches!(ended, Ended::Failed)) {
            return;
        }
        let latency = u64::try_from(asked.since.elapsed().as_millis()).unwrap_or(u64::MAX);
        let cost = record::Cost::new(latency, usages);
        let now = clock();
        let mut tops = self.tops.lock().unwrap_or_else(PoisonError::into_inner);
        let taking: Vec<(Metric, usize)> = Metric::ALL
            .into_iter()
            .zip(tops.iter_mut())
            .filter_map(|(metric, top)| {
                let limits = Limits::of(settings, metric);
                top.turn(&limits, now);
                top.takes(&limits, metric, cost.of(metric))
                    .then_some((metric, limits.size))
            })
            .collect();
        let is_followed = self.finished.is_followed(settings, now);
        if taking.is_empty() && !is_followed {
            return;
        }
        let longest = settings::longest_source(settings);
        let record = Arc::new(Record::new((asked, task), who(), (cost, ended), longest));
        if is_followed {
            self.finished.put(Arc::clone(&record), now);
        }
        for (metric, top) in Metric::ALL.into_iter().zip(tops.iter_mut()) {
            if let Some((_, size)) = taking.iter().find(|(taker, _)| *taker == metric) {
                top.put(metric, Arc::clone(&record), *size);
            }
        }
    }

    /// The searches that ended lately, once somebody asked for them before.
    pub(crate) fn finished(&self, settings: &Store) -> Vec<Arc<Record>> {
        self.finished.follow(settings, clock())
    }

    /// How many searches of this window are kept, for each metric.
    pub(crate) fn sizes(&self) -> [usize; Metric::ALL.len()] {
        let tops = self.tops.lock().unwrap_or_else(PoisonError::into_inner);
        tops.each_ref().map(Top::len)
    }

    /// The top searches by `metric` of this window and the one before.
    pub(crate) fn top(&self, settings: &Store, metric: Metric) -> Vec<Arc<Record>> {
        let mut tops = self.tops.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = Metric::ALL.into_iter().zip(tops.iter_mut());
        let found = all.find(|(one, _)| *one == metric);
        found.map_or_else(Vec::new, |(_, top)| {
            top.turn(&Limits::of(settings, metric), clock());
            top.all().cloned().collect()
        })
    }
}

#[cfg(test)]
mod tests;
