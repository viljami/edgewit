//! Which memories have run out (ADR 0370), as queries. The same queries count for a dry run and delete for a real one, so
//! both agree. The names and words of the answers are those of OpenSearch.

use serde_json::{Value, json};

use crate::{
    CONTAINER, CREATED, NAMESPACE, SESSION, UPDATED,
    kind::Kind,
    retention::{COUNT, DAYS, Rule},
};

/// The field of a container that says when its conversations were first compared with what was said.
pub const BASELINE: &str = "orphan_sweep_baseline_time";

/// Whether a memory stays whatever the rules say.
pub const PINNED: &str = "pinned";

/// How many memories are looked at together.
pub const PAGE: u64 = 1000;

/// Times below this are in seconds, as some versions of OpenSearch wrote them.
const MILLIS: i64 = 10_000_000_000;

const DAY: i64 = 24 * 60 * 60 * 1000;

/// The time `days` before `now`.
#[must_use]
pub fn ago(now: i64, days: i64) -> i64 {
    now.saturating_sub(days.saturating_mul(DAY))
}

/// The time that `value` says in milliseconds.
#[must_use]
pub fn time(value: &Value) -> Option<i64> {
    let written = value.as_str().and_then(|text| text.parse().ok());
    let time = value.as_i64().or(written)?;
    Some(if (1..MILLIS).contains(&time) {
        time * 1000
    } else {
        time
    })
}

/// The query for times in `field` before `cutoff`.
fn before(field: &str, cutoff: i64) -> Value {
    let range = |range: Value| json!({"range": {field: range}});
    json!({"bool": {"minimum_should_match": 1, "should": [
        range(json!({"gte": MILLIS, "lt": cutoff})),
        range(json!({"lt": MILLIS.min(cutoff / 1000)})),
    ]}})
}

/// The query for the memories in `container` for which all of `filter` and none of `not` holds.
fn within(container: &str, filter: impl IntoIterator<Item = Value>, not: &[Value]) -> Value {
    let mut all = vec![json!({"term": {CONTAINER: container}})];
    all.extend(filter);
    json!({"bool": {"filter": all, "must_not": not}})
}

fn pinned_query() -> Value {
    json!({"term": {PINNED: true}})
}

/// The time of the memories of `kind` that counts.
fn clock(kind: Kind) -> &'static str {
    match kind {
        Kind::Working | Kind::History => CREATED,
        Kind::Sessions | Kind::LongTerm => UPDATED,
    }
}

/// Memories that one limit of a rule is about.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// The name of the limit.
    pub reason: &'static str,
    /// The memories that it is about.
    pub query: Value,
    /// How many of them stay, the newest.
    pub keep: u64,
    clock: &'static str,
}

impl Step {
    /// The search for the oldest ones, after those that ended with `after`; without `size` it only counts.
    #[must_use]
    pub fn oldest(&self, size: u64, after: Option<&Value>) -> Value {
        let mut search = json!({
            "query": self.query, "size": size, "track_total_hits": true, "_source": false,
            "sort": [{self.clock: "asc"}, {"_id": "asc"}],
        });
        if let Some(after) = after {
            search["search_after"] = after.clone();
        }
        search
    }

    /// The query for those with one of `ids` that it is still about: one that was used or pinned since then stays.
    #[must_use]
    pub fn only(&self, ids: &[String]) -> Value {
        json!({"bool": {"filter": [self.query, {"ids": {"values": ids}}]}})
    }
}

/// What `rule` says about the memories of `kind` in `container` at `now`: first those that are too old, then the oldest of
/// the others that are too many.
#[must_use]
pub fn steps(kind: Kind, rule: &Rule, container: &str, now: i64) -> Vec<Step> {
    let clock = clock(kind);
    let old = rule.days().map(|days| before(clock, ago(now, days)));
    let old_ones = old.clone().map(|old| Step {
        reason: DAYS,
        query: within(container, [old], &[pinned_query()]),
        keep: 0,
        clock,
    });
    let too_many = rule.count().map(|count| {
        let mut not = vec![pinned_query()];
        not.extend(old);
        Step {
            reason: COUNT,
            query: within(container, [], &not),
            keep: count.unsigned_abs(),
            clock,
        }
    });
    old_ones.into_iter().chain(too_many).collect()
}

/// The query for the pinned memories in `container`.
#[must_use]
pub fn pinned(container: &str) -> Value {
    within(container, [pinned_query()], &[])
}

/// The query for the memories of `kind` in `container` that only stay because they are pinned, if `rule` limits the days.
#[must_use]
pub fn spared(kind: Kind, rule: &Rule, container: &str, now: i64) -> Option<Value> {
    let old = before(clock(kind), ago(now, rule.days()?));
    Some(within(container, [pinned_query(), old], &[]))
}

/// The query for conversations with `ids`.
fn said_in(ids: &[String]) -> Value {
    json!({"bool": {"minimum_should_match": 1, "should": [
        {"terms": {SESSION: ids}}, {"terms": {in_namespace(SESSION): ids}},
    ]}})
}

fn in_namespace(name: &str) -> String {
    format!("{NAMESPACE}.{name}")
}

/// The query for what was said in the conversations `ids` of `container`.
#[must_use]
pub fn words(container: &str, ids: &[String]) -> Value {
    within(container, [said_in(ids)], &[])
}

/// The query for what was said in `container` before `cutoff`.
#[must_use]
pub fn old_words(container: &str, cutoff: i64) -> Value {
    within(container, [before(CREATED, cutoff)], &[])
}

/// The query for what was said before `cutoff` in the conversations `ids` of `container`.
#[must_use]
pub fn orphans(container: &str, ids: &[String], cutoff: i64) -> Value {
    within(container, [said_in(ids), before(CREATED, cutoff)], &[])
}

/// The query for what was said in `container` before `cutoff` by nobody in no conversation.
#[must_use]
pub fn strays(container: &str, cutoff: i64) -> Value {
    let named = |field: String| json!({"exists": {"field": field}});
    let mut not = vec![named(SESSION.to_owned())];
    not.extend([SESSION, "user_id", "agent_id"].map(|name| named(in_namespace(name))));
    within(container, [before(CREATED, cutoff)], &not)
}

/// The search for the conversations in which something was said in `container` before `cutoff`, after the one that `after`
/// names. The ids are in the buckets of the aggregation `sessions`.
#[must_use]
pub fn conversations(container: &str, cutoff: i64, after: Option<&Value>) -> Value {
    let mut all = json!({"size": PAGE, "sources": [{SESSION: {"terms": {"field": SESSION}}}]});
    if let Some(after) = after {
        all["after"] = after.clone();
    }
    json!({"size": 0, "query": old_words(container, cutoff), "aggs": {"sessions": {"composite": all}}})
}

#[cfg(test)]
mod tests;
