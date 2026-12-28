//! How often a model may be called (ADR 0373): so many requests in a unit of time, for everybody or for one user. Each
//! node lets its share of them through.

use std::{collections::HashMap, time::Instant};

use serde::{Deserialize, Serialize};

use crate::{
    Refusal,
    fields::{object, text},
};

/// The units of time, by the names that Java gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Unit {
    Nanoseconds,
    Microseconds,
    Milliseconds,
    Seconds,
    Minutes,
    Hours,
    Days,
}

impl Unit {
    fn named(name: &str) -> Result<Self, Refusal> {
        Ok(match name {
            "NANOSECONDS" => Self::Nanoseconds,
            "MICROSECONDS" => Self::Microseconds,
            "MILLISECONDS" => Self::Milliseconds,
            "SECONDS" => Self::Seconds,
            "MINUTES" => Self::Minutes,
            "HOURS" => Self::Hours,
            "DAYS" => Self::Days,
            _ => {
                return Err(Refusal::bad(format!(
                    "No enum constant java.util.concurrent.TimeUnit.{name}"
                )));
            }
        })
    }

    const fn seconds(self) -> f64 {
        match self {
            Self::Nanoseconds => 1e-9,
            Self::Microseconds => 1e-6,
            Self::Milliseconds => 1e-3,
            Self::Seconds => 1.0,
            Self::Minutes => 60.0,
            Self::Hours => 3600.0,
            Self::Days => 86400.0,
        }
    }
}

/// A limit as it is kept. One without a number or without a unit limits nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<Unit>,
}

impl Limit {
    /// The limit that `value` describes.
    ///
    /// # Errors
    ///
    /// Its number is none or below zero, or there is no such unit.
    pub fn read(value: &serde_json::Value) -> Result<Self, Refusal> {
        let fields = object(value, "rate_limiter")?;
        let limit = text(fields, "limit")?;
        if limit.is_some() && number(limit.as_deref()).is_none() {
            return Err(Refusal::parse("Limit field must be a positive number."));
        }
        let unit = text(fields, "unit")?;
        Ok(Self {
            limit,
            unit: unit.map(|name| Unit::named(&name)).transpose()?,
        })
    }

    /// Takes what `changes` name, and keeps the rest.
    pub fn update(&mut self, changes: Self) {
        self.limit = changes.limit.or(self.limit.take());
        self.unit = changes.unit.or(self.unit);
    }

    /// Whether it says nothing at all.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.limit.is_none() && self.unit.is_none()
    }

    /// How many requests it lets through at once and in a second, when `nodes` nodes share it.
    fn shared(&self, nodes: usize) -> Option<(f64, f64)> {
        let nodes = u32::try_from(nodes.max(1)).unwrap_or(u32::MAX);
        let share = number(self.limit.as_deref())? / f64::from(nodes);
        Some((share.max(1.0), share / self.unit?.seconds()))
    }
}

fn number(limit: Option<&str>) -> Option<f64> {
    let number: f64 = limit?.trim().parse().ok()?;
    (number.is_finite() && number >= 0.0).then_some(number)
}

/// The requests that a limit still lets through, which grow again with time.
#[derive(Debug)]
struct Bucket {
    /// What it was made for.
    limit: Limit,
    nodes: usize,
    left: f64,
    seen: Instant,
}

/// Whose requests are counted: those for a model, of everybody or of one user.
pub type Whose = (String, Option<String>);

/// What this node still lets through.
#[derive(Debug, Default)]
pub struct Buckets(HashMap<Whose, Bucket>);

impl Buckets {
    /// Whether `limit`, which `nodes` nodes share, lets one more request of `whose` through at `now`. One that has changed
    /// begins anew.
    pub fn take(&mut self, whose: Whose, limit: &Limit, nodes: usize, now: Instant) -> bool {
        let Some((most, rate)) = limit.shared(nodes) else {
            return true;
        };
        let new = || Bucket {
            limit: limit.clone(),
            nodes,
            left: most,
            seen: now,
        };
        let bucket = self.0.entry(whose).or_insert_with(new);
        if bucket.limit != *limit || bucket.nodes != nodes {
            *bucket = new();
        }
        let since = now.saturating_duration_since(bucket.seen).as_secs_f64();
        bucket.left = since.mul_add(rate, bucket.left).min(most);
        bucket.seen = now;
        let is_free = bucket.left >= 1.0;
        if is_free {
            bucket.left -= 1.0;
        }
        is_free
    }

    /// Forgets the models that `is_there` does not know.
    pub fn keep(&mut self, is_there: impl Fn(&str) -> bool) {
        self.0.retain(|(model, _), _| is_there(model));
    }
}

#[cfg(test)]
mod tests;
