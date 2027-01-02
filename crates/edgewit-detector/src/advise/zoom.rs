//! How much time lies between documents: histograms with ever shorter or longer buckets, until the middling time between
//! two buckets with documents is about that of a bucket.

use serde_json::{Value, json};

use super::{MINUTE, Of, body, minutes_up, time};
use crate::definition::Definition;

/// The most buckets, and how often it looks before it has the search choose the buckets.
const BUCKETS: i64 = 256;
const MOST_LOOKS: u8 = 10;

/// One look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zoom {
    /// The length of a bucket, in minutes.
    minutes: i64,
    /// Whether it gets longer. At first it gets shorter.
    grows: bool,
    looks: u8,
    /// The oldest and the newest time of the documents.
    times: (i64, i64),
}

/// What a look found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// How many minutes lie between documents, if that can be said.
    Gap(Option<i64>),
    /// Nothing yet: this is next.
    Next(Zoom),
}

/// The search that says where to begin.
#[must_use]
pub fn first(detector: &Definition, of: Of) -> Value {
    let field = &detector.time_field;
    let aggregations =
        json!({"oldest": {"min": {"field": field}}, "newest": {"max": {"field": field}}});
    let mut search = body(&of.clauses(detector), &aggregations);
    search["track_total_hits"] = json!(true);
    search
}

impl Zoom {
    /// The first look after the `answer` to [`first`]; `None` without two documents of different times.
    #[must_use]
    pub fn begin(answer: &Value) -> Option<Self> {
        let oldest = time(&answer["aggregations"]["oldest"])?;
        let newest = time(&answer["aggregations"]["newest"])?;
        let found = answer["hits"]["total"]["value"].as_i64()?;
        (oldest < newest && found >= 2).then(|| Self {
            minutes: minutes_up((newest - oldest) / found).max(1),
            grows: false,
            looks: 0,
            times: (oldest, newest),
        })
    }

    /// Its search.
    #[must_use]
    pub fn body(&self, detector: &Definition, of: Of) -> Value {
        let field = &detector.time_field;
        let mut filter = of.clauses(detector);
        let first = json!({"first": {"min": {"field": field}}});
        if self.looks > MOST_LOOKS {
            let buckets = json!({"auto_date_histogram": {"field": field, "buckets": BUCKETS}, "aggregations": first});
            return body(&filter, &json!({"buckets": buckets}));
        }
        let every = self.minutes * MINUTE;
        let (oldest, newest) = self.times;
        if (newest - oldest) / every > BUCKETS {
            let start = newest - every * BUCKETS;
            let range = json!({"gte": start, "format": "epoch_millis"});
            filter.push(json!({"range": {(field): range}}));
        }
        let histogram = json!({
            "field": field, "fixed_interval": format!("{}m", self.minutes), "min_doc_count": 1
        });
        body(
            &filter,
            &json!({"buckets": {"date_histogram": histogram, "aggregations": first}}),
        )
    }

    /// What the `answer` to its search says.
    #[must_use]
    pub fn read(self, answer: &Value) -> Seen {
        let buckets = answer["aggregations"]["buckets"]["buckets"].as_array();
        let buckets = buckets.into_iter().flatten();
        let full: Vec<&Value> = buckets.filter(|bucket| bucket["doc_count"] != 0).collect();
        let firsts: Vec<i64> = full
            .iter()
            .filter_map(|bucket| time(&bucket["first"]))
            .collect();
        let gaps = firsts.windows(2).map(|pair| pair[1] - pair[0]);
        let mut gaps: Vec<i64> = gaps.filter(|gap| *gap > 0).collect();
        gaps.sort_unstable();
        if self.looks > MOST_LOOKS {
            return Seen::Gap(gaps.first().map(|gap| minutes_up(*gap)));
        }
        if let Some(gap) = middle(&gaps).map(minutes_up)
            && 2 * gap > self.minutes
            && gap < 2 * self.minutes
        {
            return Seen::Gap(Some(gap));
        }
        let every = self.minutes * MINUTE;
        let keys = full.iter().filter_map(|bucket| bucket["key"].as_i64());
        let keys: Vec<i64> = keys.collect();
        let has_holes = keys.windows(2).any(|pair| pair[1] - pair[0] > every);
        let grows = self.grows || has_holes || self.minutes <= 1;
        Seen::Next(Self {
            minutes: if grows {
                2 * self.minutes
            } else {
                self.minutes / 2
            },
            grows,
            looks: self.looks + 1,
            ..self
        })
    }
}

/// The one in the middle of `sorted`, or the mean of the two that are, rounded up.
fn middle(sorted: &[i64]) -> Option<i64> {
    let at = sorted.len() / 2;
    let upper = *sorted.get(at)?;
    if sorted.len() % 2 == 1 {
        return Some(upper);
    }
    let lower = *sorted.get(at.checked_sub(1)?)?;
    Some(lower + (upper - lower + 1) / 2)
}

#[cfg(test)]
mod tests;
