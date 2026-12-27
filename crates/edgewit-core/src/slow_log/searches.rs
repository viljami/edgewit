//! The search slow log: a line for each shard whose part of a search took too long.

use std::{sync::Arc, time::Duration};

use super::{Line, compact, took_text};
use crate::{
    search::{Target, request::SearchRequest},
    settings::slow_logs::Phase,
};

/// What the slow log says of a search besides its times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The body as it was sent, without spaces.
    source: String,
    /// The client's `X-Opaque-Id`.
    id: Option<String>,
}

impl Asked {
    /// What to say of the search for `body` on `targets`; `None` when none of their indices has a slow log.
    #[must_use]
    pub fn of(targets: &[Target], body: &[u8], id: Option<String>) -> Option<Arc<Self>> {
        let logs = |(meta, _): &Target| {
            let has = |phase| meta.settings.slow_log(phase).is_some();
            has(Phase::Query) || has(Phase::Fetch)
        };
        targets.iter().any(logs).then(|| {
            let source = compact(&String::from_utf8_lossy(body));
            Arc::new(Self { source, id })
        })
    }
}

/// The times of a search on each of its targets, for those of its indices that have a slow log.
#[derive(Debug)]
pub struct Times<'a> {
    targets: &'a [Target],
    request: &'a SearchRequest,
    /// The matches on each target that was searched.
    totals: Vec<u64>,
}

impl<'a> Times<'a> {
    #[must_use]
    pub fn new(targets: &'a [Target], request: &'a SearchRequest) -> Self {
        Self {
            targets,
            request,
            totals: Vec::new(),
        }
    }

    /// The next target was searched in `took` and has `total` matches.
    pub fn searched(&mut self, took: Duration, total: u64) {
        self.totals.push(total);
        self.log(Phase::Query, self.totals.len() - 1, took);
    }

    /// The hits of `places`, which are targets, were read in `took`. Each target had its share of the time.
    pub fn fetched(&self, took: Duration, places: impl Iterator<Item = usize>) {
        if self.request.asked.is_none() {
            return;
        }
        for (place, took) in shared(took, self.targets.len(), places) {
            self.log(Phase::Fetch, place, took);
        }
    }

    fn log(&self, phase: Phase, place: usize, took: Duration) {
        if let Some(line) = self.line(phase, place, took) {
            line.write();
        }
    }

    /// The line for `phase` on a target, if `took` was too long.
    fn line(&self, phase: Phase, place: usize, took: Duration) -> Option<Line> {
        let asked = self.request.asked.as_ref()?;
        let (meta, shard) = &self.targets[place];
        let level = meta.settings.slow_log(phase)?.level(took)?;
        let total = match self.request.shown_total(self.totals[place]) {
            Some((total, true)) => format!("{total} hits"),
            Some((total, false)) => format!("{total}+ hits"),
            None => "-1".to_owned(),
        };
        let search_type = if self.request.dfs {
            "DFS_QUERY_THEN_FETCH"
        } else {
            "QUERY_THEN_FETCH"
        };
        let message = format!(
            "[{}][{}] {}, total_hits[{total}], stats[{}], search_type[{search_type}], total_shards[{}], source[{}], \
             id[{}]",
            meta.name,
            shard.number(),
            took_text(took),
            self.request.stats.join(","),
            self.targets.len(),
            asked.source,
            asked.id.as_deref().unwrap_or_default(),
        );
        Some(Line::new(phase, level, &message))
    }
}

/// `took` for the hits of `places`, each a target of `targets`: each target with hits, and its share of the time.
fn shared(
    took: Duration,
    targets: usize,
    places: impl IntoIterator<Item = usize>,
) -> Vec<(usize, Duration)> {
    let mut hits = vec![0_u32; targets];
    for place in places {
        hits[place] += 1;
    }
    let all: u32 = hits.iter().sum();
    let with_hits = hits.into_iter().enumerate().filter(|(_, hits)| *hits > 0);
    with_hits
        .map(|(place, hits)| (place, took * hits / all))
        .collect()
}

#[cfg(test)]
mod tests;
