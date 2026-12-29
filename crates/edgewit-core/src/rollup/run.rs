//! One run of a rollup job (ADR 0013, ADR 0393): the source's buckets, a page at a time, become documents of the
//! target index, one per bucket of all dimensions together, holding the bucket's document count and metrics. Ids are
//! derived from the bucket's keys, so running a window again replaces its documents instead of adding more.

mod failure;
mod intervals;
mod page;
mod source;
mod target;

use std::time::Instant;

use serde_json::{Value, json};

pub(crate) use self::target::owners;
pub use self::{page::DOC_COUNT, page::Document};
use self::{page::Reads, source::Source};
use super::{Dimension, Job, jobs::Stats};
use crate::{
    aggs::{
        calendar::{self, Rounding},
        zone::Zone,
    },
    engine::{Engine, peers::change},
};

/// What a run did, and where a continuous job goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outcome {
    pub stats: Stats,
    /// The first bucket not rolled up yet; `None` when the source holds nothing to roll up.
    pub next_window_start: Option<i64>,
}

/// Rolls up `job`'s source: everything, or for a continuous job one window after the other from `from` (`None`: from
/// the source's earliest document) to the last that ended before `now - delay`. `outcome` tells how far it came, also
/// when it fails.
///
/// # Errors
///
/// The failure reason `_explain` reports.
pub fn run(
    engine: &Engine,
    job: &Job,
    from: Option<i64>,
    now: i64,
    outcome: &mut Outcome,
) -> Result<(), String> {
    outcome.next_window_start = from;
    let source = Source::of(engine, &job.source_index)?;
    let reads = source.reads(job)?;
    let mut index = String::new();
    // In a cluster the other nodes open the target's shards before its documents reach them.
    change(source.peers.as_deref(), &mut || {
        index = target::prepare(engine, job, source.first(), reads)?;
        Ok(())
    })?;
    let windows = Windows::of(job)?;
    let mut run = Run {
        engine,
        job,
        source,
        reads,
        index,
        size: job.page_size,
    };
    if !job.continuous {
        return run.pages(None, &mut outcome.stats);
    }
    let start = match from {
        Some(from) => from,
        None => match run.earliest()? {
            Some(first) => windows.round(first),
            None => return Ok(()),
        },
    };
    outcome.next_window_start = Some(start);
    let (mut start, now) = (start, now.saturating_sub(job.delay.unwrap_or(0)));
    loop {
        let end = windows.next(start);
        if end > now {
            return Ok(());
        }
        run.pages(Some((start, end)), &mut outcome.stats)?;
        start = end;
        outcome.next_window_start = Some(start);
    }
}

/// The windows of a job: the buckets of its date histogram.
pub struct Windows {
    interval: crate::aggs::request::Interval,
    zone: Zone,
}

impl Windows {
    /// # Errors
    ///
    /// The interval cannot be used.
    pub fn of(job: &Job) -> Result<Self, String> {
        let Some(Dimension::DateHistogram {
            interval_kind,
            interval,
            timezone,
            ..
        }) = job.dimensions.first()
        else {
            return Err("The first dimension must be a date histogram".to_owned());
        };
        let zone = timezone.as_deref().map(Zone::parse);
        Ok(Self {
            interval: calendar::parse(interval_kind, interval)?,
            zone: zone.flatten().unwrap_or(Zone::UTC),
        })
    }

    fn rounding(&self) -> Rounding<'_> {
        Rounding {
            interval: self.interval,
            offset: 0,
            zone: &self.zone,
        }
    }

    /// The start of the window with the time `at`.
    #[must_use]
    pub fn round(&self, at: i64) -> i64 {
        self.rounding().round(at)
    }

    /// The end of the window that starts at `start`.
    #[must_use]
    pub fn next(&self, start: i64) -> i64 {
        self.rounding().next(start)
    }
}

struct Run<'a> {
    engine: &'a Engine,
    job: &'a Job,
    source: Source<'a>,
    reads: Reads,
    /// Where the documents go.
    index: String,
    /// How many buckets a page has.
    size: u64,
}

impl Run<'_> {
    /// The time of the source's first document, in milliseconds.
    fn earliest(&self) -> Result<Option<i64>, String> {
        let dates = self.job.dimensions.first();
        let field = dates.map(|dates| self.reads.dimension(dates));
        let body = json!({"size": 0, "aggs": {"first": {"min": {"field": field}}}});
        let first = self.source.query(&body)?["first"]["value"].as_f64();
        Ok(first.and_then(|first| format!("{first:.0}").parse().ok()))
    }

    /// Rolls up the documents in `window`, or all, page by page. The last page is the one without buckets.
    fn pages(&mut self, window: Option<(i64, i64)>, stats: &mut Stats) -> Result<(), String> {
        let mut after: Option<Value> = None;
        loop {
            let body = page::body(self.job, self.reads, window, self.size, after.as_ref());
            let searched = Instant::now();
            let mut answer = match self.source.query(&body) {
                // Too much for one search: go on with pages of half as many buckets.
                Err(reason) if self.size > 1 && failure::over_limit(&reason) => {
                    self.size /= 2;
                    continue;
                }
                answer => answer?,
            };
            stats.search_time_in_millis += elapsed_ms(searched);
            stats.pages_processed += 1;
            let buckets = answer["pages"]["buckets"].take();
            let mut documents = Vec::new();
            for bucket in buckets.as_array().into_iter().flatten() {
                let (document, count) = page::document(self.job, self.reads, bucket);
                stats.documents_processed += count;
                documents.push(document);
            }
            let written = documents.len();
            let indexed = Instant::now();
            target::write(self.engine, &self.index, documents)?;
            stats.index_time_in_millis += elapsed_ms(indexed);
            stats.rollups_indexed += u64::try_from(written).unwrap_or(u64::MAX);
            match answer["pages"]["after_key"].take() {
                Value::Null => return Ok(()),
                key => after = Some(key),
            }
        }
    }
}

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
