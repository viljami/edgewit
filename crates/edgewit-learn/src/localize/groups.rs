//! The groups that add most to a change.

use std::cmp::Ordering;

use serde_json::{Value, json};

use super::{PAGE, Request, values};
use crate::Fault;

/// A group in one stretch of time.
#[derive(Debug, Clone, PartialEq)]
struct Group {
    key: Vec<String>,
    before: f64,
    now: f64,
}

impl Group {
    fn change(&self) -> f64 {
        self.now - self.before
    }

    fn show(&self) -> Value {
        json!({"key": self.key, "contribution_value": self.change(), "base_value": self.before, "new_value": self.now})
    }
}

/// The groups of a stretch whose metric is `overall`, and was `before` in the first one.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    overall: f64,
    before: f64,
    groups: Vec<Group>,
}

impl Found {
    /// Keeps the `most` groups with the largest changes, or with the smallest where the metric itself is not above 0.
    fn cut(&mut self, most: usize) {
        let is_up = self.overall > 0.0;
        self.groups.sort_by(|left, right| {
            let order = left.change().total_cmp(&right.change());
            if is_up { order.reverse() } else { order }
        });
        self.groups.truncate(most);
    }
}

/// The groups in each stretch that differs from the first one.
#[derive(Debug, Clone, PartialEq)]
pub struct Groups<'a> {
    request: &'a Request,
    metric: &'a str,
    found: Vec<Found>,
}

/// The way a number points: up, down or nowhere.
fn way(number: f64) -> Option<Ordering> {
    number.partial_cmp(&0.0)
}

impl<'a> Groups<'a> {
    /// None yet, for the stretches where `metric` is each of `changed`; it was `before` in the first one.
    #[must_use]
    pub fn new(request: &'a Request, metric: &'a str, before: f64, changed: &[f64]) -> Self {
        let found = changed.iter().map(|overall| Found {
            overall: *overall,
            before,
            groups: Vec::new(),
        });
        Self {
            request,
            metric,
            found: found.collect(),
        }
    }

    /// Adds the groups in `answer`, that of a search of [`Request::grouped`], and gives the key to go on after.
    ///
    /// # Errors
    ///
    /// The metric is not one number.
    pub fn add(&mut self, answer: &Value) -> Result<Option<Value>, Fault> {
        let answer = &answer["aggregations"]["groups"];
        for bucket in answer["buckets"].as_array().into_iter().flatten() {
            let values = values(bucket, self.metric)?;
            let Some(((_, before), later)) = values.split_first() else {
                continue;
            };
            let key = self.request.attributes.iter().map(|name| {
                let value = &bucket["key"][name.as_str()];
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned)
            });
            let key: Vec<String> = key.collect();
            for (found, (count, now)) in self.found.iter_mut().zip(later) {
                if *count > 0 {
                    found.groups.push(Group {
                        key: key.clone(),
                        before: *before,
                        now: *now,
                    });
                }
            }
        }
        for found in &mut self.found {
            if found.groups.len() >= self.request.most.saturating_add(PAGE) {
                found.cut(self.request.most);
            }
        }
        Ok(answer.get("after_key").cloned())
    }

    /// The groups of each stretch that changed the way that the metric of all documents did, those with the most first.
    #[must_use]
    pub fn show(mut self) -> Vec<Vec<Value>> {
        let most = self.request.most;
        let shown = self.found.iter_mut().map(|found| {
            found.cut(most);
            let to = way(found.overall - found.before);
            let groups = found.groups.iter();
            groups
                .filter(|group| way(group.change()) == to)
                .map(Group::show)
                .collect()
        });
        shown.collect()
    }
}

#[cfg(test)]
mod tests;
