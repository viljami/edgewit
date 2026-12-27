//! How often the workbench did something on this node.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use edgewit_core::search::now;
use serde_json::{Map, Value, json};

use super::{Answer, Ask, plain, run::Type, settings, wrong};
use crate::{info::OPENSEARCH_VERSION, params, render};

const MINUTE: i64 = 60_000;

/// How many full minutes count as the last ones.
const LAST: i64 = 5;

/// What is counted, by its path in the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Event {
    Imported,
    FromModel,
    FromClicks,
    Experiment,
    Pairwise,
    Pointwise,
    Hybrid,
}

const EVENTS: [(Event, &str, &str); 7] = [
    (
        Event::Imported,
        "judgments",
        "import_judgment_rating_generations",
    ),
    (
        Event::FromModel,
        "judgments",
        "llm_judgment_rating_generations",
    ),
    (
        Event::FromClicks,
        "judgments",
        "ubi_judgment_rating_generations",
    ),
    (Event::Experiment, "experiments", "experiment_executions"),
    (
        Event::Pairwise,
        "experiments",
        "experiment_pairwise_comparison_executions",
    ),
    (
        Event::Pointwise,
        "experiments",
        "experiment_pointwise_evaluation_executions",
    ),
    (
        Event::Hybrid,
        "experiments",
        "experiment_hybrid_optimizer_executions",
    ),
];

/// The only fact that is no count.
const VERSION: &str = "cluster_version";

impl From<Type> for Event {
    fn from(kind: Type) -> Self {
        match kind {
            Type::Pairwise => Self::Pairwise,
            Type::Pointwise => Self::Pointwise,
            Type::Hybrid => Self::Hybrid,
        }
    }
}

/// One count: all, when the last one was, and how many there were in the last minutes.
#[derive(Debug, Clone, Default)]
struct Count {
    all: u64,
    last: i64,
    minutes: BTreeMap<i64, u64>,
}

impl Count {
    fn add(&mut self, now: i64) {
        let minute = now / MINUTE;
        self.all += 1;
        self.last = now;
        self.minutes.retain(|at, _| *at >= minute - LAST);
        *self.minutes.entry(minute).or_default() += 1;
    }

    /// With what else is known at `now`.
    fn shown(&self, now: i64) -> Value {
        let minute = now / MINUTE;
        let last = self.minutes.range(minute - LAST..minute);
        json!({
            "value": self.all, "stat_type": "timestamped_event_counter",
            "trailing_interval_value": last.map(|(_, count)| count).sum::<u64>(),
            "minutes_since_last_event": minute - self.last / MINUTE,
        })
    }
}

/// All counts of a node.
#[derive(Debug, Default)]
pub struct Counts(Mutex<BTreeMap<Event, Count>>);

impl Counts {
    pub(super) fn add(&self, event: Event) {
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        counts.entry(event).or_default().add(now());
    }

    /// An experiment of `kind` ran.
    pub(super) fn ran(&self, kind: Type) {
        self.add(Event::Experiment);
        self.add(kind.into());
    }

    /// The counts that are `wanted`, by their paths.
    fn shown(&self, wanted: impl Fn(&str) -> bool) -> Vec<([&'static str; 2], Value)> {
        let counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = now();
        let events = EVENTS.into_iter().filter(|(_, _, name)| wanted(name));
        let shown = events.map(|(event, group, name)| {
            let count = counts.get(&event).cloned().unwrap_or_default();
            ([group, name], count.shown(now))
        });
        shown.collect()
    }
}

/// How an answer looks.
struct Shape {
    flat: bool,
    metadata: bool,
}

impl Shape {
    fn put(&self, stats: &[([&str; 2], Value)]) -> Value {
        let mut shown = json!({});
        for ([group, name], stat) in stats {
            let stat = if self.metadata { stat } else { &stat["value"] };
            if self.flat || group.is_empty() {
                let path = [*group, *name].join(".");
                shown[path.trim_start_matches('.')] = stat.clone();
            } else {
                shown[*group][*name] = stat.clone();
            }
        }
        shown
    }
}

/// Handles `GET /_plugins/_search_relevance/stats`: how often this node made judgments and ran experiments. After
/// another `/` come the names of the numbers to show.
///
/// # Errors
///
/// 400 for a number that there is not, 403 when they are turned off.
#[utoipa::path(
    get,
    path = "/_plugins/_search_relevance/stats",
    responses(
        (status = 200, description = "The numbers."),
        (status = 400, description = "There is no such number."),
        (status = 403, description = "They are turned off.")
    )
)]
pub fn all(ask: &Ask, nodes: Option<&str>, names: &str) -> Answer {
    const FLAGS: [&str; 5] = [
        "flat_stat_paths",
        "include_metadata",
        "include_individual_nodes",
        "include_all_nodes",
        "include_info",
    ];
    if !ask.state.node.settings.is_on(settings::STATS) {
        return Err(plain(403, "Search Relevance Workbench stats is disabled"));
    }
    let known = [FLAGS.as_slice(), &["timeout"]].concat();
    params::check(&ask.uri, &ask.query, &known)?;
    let pretty = render::is_pretty(&ask.query)?;
    let flag =
        |name, default| params::boolean(&ask.query, name).map(|flag| flag.unwrap_or(default));
    let shape = Shape {
        flat: flag(FLAGS[0], false)?,
        metadata: flag(FLAGS[1], false)?,
    };
    let names = names.to_lowercase();
    let names: Vec<&str> = names.split(',').filter(|name| !name.is_empty()).collect();
    let is_known =
        |name: &&str| *name == VERSION || EVENTS.iter().any(|(_, _, known)| known == name);
    let unknown: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| !is_known(name))
        .collect();
    if !unknown.is_empty() {
        return Err(wrong(format!(
            "request [{}] contains unrecognized stat{}: [{}]",
            ask.uri.path(),
            if unknown.len() > 1 { "s" } else { "" },
            unknown.join("], [")
        )));
    }
    let wanted = |name: &str| names.is_empty() || names.contains(&name);
    let node = &ask.state.node;
    let is_asked = nodes.is_none_or(|nodes| nodes.split(',').any(|id| id == node.id));
    let stats = if is_asked {
        node.relevance.shown(wanted)
    } else {
        Vec::new()
    };
    let mut answer = Map::new();
    let count = u8::from(is_asked);
    answer.insert(
        "_nodes".into(),
        json!({"total": count, "successful": count, "failed": 0}),
    );
    answer.insert("cluster_name".into(), json!(node.cluster_name));
    if flag(FLAGS[4], true)? {
        let version = json!({"value": OPENSEARCH_VERSION, "stat_type": "info_string"});
        let info = [(["", VERSION], version)];
        let info = if wanted(VERSION) { &info[..] } else { &[] };
        answer.insert("info".into(), shape.put(info));
    }
    if flag(FLAGS[3], true)? {
        answer.insert("all_nodes".into(), shape.put(&stats));
    }
    if flag(FLAGS[2], true)? {
        let mut nodes = json!({});
        if is_asked {
            nodes[&node.id] = shape.put(&stats);
        }
        answer.insert("nodes".into(), nodes);
    }
    Ok(render::json(&Value::Object(answer), pretty))
}

#[cfg(test)]
mod tests;
