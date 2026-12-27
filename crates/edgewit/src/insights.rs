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
pub(crate) mod record;
pub mod settings;
mod top;

use self::{
    cost::Usage,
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
}

/// Epoch milliseconds.
fn clock() -> u64 {
    u64::try_from(now()).unwrap_or_default()
}

/// What a search asks, and when it started.
pub(crate) struct Asked {
    /// The indices as the request names them; empty for all.
    indices: String,
    source: Bytes,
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
            dfs: false,
            is_profiled: false,
            at: clock(),
            since: Instant::now(),
        }
    }
}

/// The top searches of a node, for each metric.
#[derive(Debug, Default)]
pub struct Insights {
    tops: Mutex<[Top; Metric::ALL.len()]>,
}

impl Insights {
    /// Notes the search `asked` of `who`, which cost `usages` and has the `answer`, if it is among the top ones. One that failed
    /// before any node searched does not count.
    pub(crate) fn note(
        &self,
        settings: &Store,
        asked: &Asked,
        who: impl FnOnce() -> Who,
        (usages, answer): (Vec<Usage>, Option<&Value>),
    ) {
        if asked.is_profiled || (usages.is_empty() && answer.is_none()) {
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
        if taking.is_empty() {
            return;
        }
        let longest = settings::longest_source(settings);
        let record = Arc::new(Record::new(asked, who(), (cost, answer), longest));
        for (metric, top) in Metric::ALL.into_iter().zip(tops.iter_mut()) {
            if let Some((_, size)) = taking.iter().find(|(taker, _)| *taker == metric) {
                top.put(metric, Arc::clone(&record), *size);
            }
        }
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
