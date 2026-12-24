//! `search.max_buckets`: the most buckets one response may show, all aggregations and levels together.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/search-settings/>

use serde_json::{Map, Value};

use super::{Agg, composite, max_buckets, request::AggKind};
use crate::error::IndexError;

/// Checks the buckets of `rendered`, the results of `aggs`. The chain a `composite` or `multi_terms` runs as is left out:
/// its buckets are counted once [`composite::collapse`] has cut them to the size asked for.
///
/// # Errors
///
/// OpenSearch's `too_many_buckets_exception` past the limit, with the count it stops at.
pub fn check(aggs: &[Agg], rendered: &Map<String, Value>) -> Result<(), IndexError> {
    let mut counter = Counter {
        limit: max_buckets(),
        count: 0,
    };
    counter.add_all(aggs, rendered)
}

/// The buckets counted so far, in OpenSearch's order, which the count in its error depends on.
struct Counter {
    limit: usize,
    count: usize,
}

impl Counter {
    fn add(&mut self, buckets: usize) -> Result<(), IndexError> {
        self.count += buckets;
        if self.count > self.limit {
            return Err(IndexError::too_many_buckets(self.limit, self.count));
        }
        Ok(())
    }

    fn add_all(&mut self, aggs: &[Agg], rendered: &Map<String, Value>) -> Result<(), IndexError> {
        for agg in aggs.iter().filter(|agg| !composite::is_chain(agg)) {
            if agg.kind.is_single() {
                if let Some(Value::Object(bucket)) = rendered.get(&agg.name) {
                    self.add_all(&agg.subs, bucket)?;
                }
                continue;
            }
            let buckets: Vec<&Map<String, Value>> = match rendered
                .get(&agg.name)
                .and_then(|value| value.get("buckets"))
            {
                Some(Value::Array(buckets)) => {
                    buckets.iter().filter_map(Value::as_object).collect()
                }
                Some(Value::Object(buckets)) => {
                    buckets.values().filter_map(Value::as_object).collect()
                }
                _ => continue,
            };
            self.add_buckets(&agg.kind, composite::subs_of(aggs, agg), &buckets)?;
        }
        Ok(())
    }

    fn add_buckets(
        &mut self,
        kind: &AggKind,
        subs: &[Agg],
        buckets: &[&Map<String, Value>],
    ) -> Result<(), IndexError> {
        match kind {
            AggKind::Range { .. }
            | AggKind::IpRange(_)
            | AggKind::GeoDistance(_)
            | AggKind::Filters(_) => {
                self.add(buckets.len())?;
                self.add_below(subs, buckets)
            }
            AggKind::Histogram { .. } | AggKind::DateHistogram { .. } => {
                let (empty, filled): (Vec<_>, Vec<_>) = buckets
                    .iter()
                    .partition(|bucket| bucket.get("doc_count") == Some(&Value::from(0)));
                self.add_below(subs, &filled)?;
                self.add(filled.len())?;
                // The empty buckets all show the same empty sub-aggregations.
                self.add_below(subs, empty.get(..1).unwrap_or_default())?;
                empty.iter().try_for_each(|_| self.add(1))
            }
            AggKind::AutoDates(_) => {
                self.add_below(subs, buckets)?;
                self.add(buckets.len())
            }
            AggKind::Composite(composite) if composite.multi.is_none() => {
                self.add_below(subs, buckets)?;
                self.add(buckets.len())
            }
            _ => {
                self.add_below(subs, buckets)?;
                buckets.iter().try_for_each(|_| self.add(1))
            }
        }
    }

    /// The buckets of the sub-aggregations `subs` inside `buckets`.
    fn add_below(
        &mut self,
        subs: &[Agg],
        buckets: &[&Map<String, Value>],
    ) -> Result<(), IndexError> {
        if subs.is_empty() {
            return Ok(());
        }
        buckets
            .iter()
            .try_for_each(|bucket| self.add_all(subs, bucket))
    }
}

#[cfg(test)]
mod tests;
