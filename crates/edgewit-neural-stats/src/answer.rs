//! What a request asks for, and the answer to it.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::names::{EVENTS, FUSION, INFO, MEMORY, SHARE, VERSION};

const METADATA: &str = "include_metadata";
const FLAT: &str = "flat_stat_paths";
const NODES: &str = "include_individual_nodes";
const ALL_NODES: &str = "include_all_nodes";
const ABOUT: &str = "include_info";
const METRICS: &str = "include_metric";

/// The parameters that are on or off, with what they are without a word about them.
pub const OPTIONS: [(&str, bool); 6] = [
    (METADATA, false),
    (FLAT, false),
    (NODES, true),
    (ALL_NODES, true),
    (ABOUT, true),
    (METRICS, true),
];

/// What a request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The last parts of the names that it wants; empty for all.
    names: BTreeSet<String>,
    /// Which of [`OPTIONS`] are on.
    options: BTreeSet<&'static str>,
}

/// The last part of the name `path`, by which requests know it.
fn short(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

impl Asked {
    /// The numbers `names`, with commas between them, or all. `options` are those of [`OPTIONS`] that are on.
    ///
    /// # Errors
    ///
    /// The names that there are not, in small letters.
    pub fn new(names: &str, options: BTreeSet<&'static str>) -> Result<Self, BTreeSet<String>> {
        let names = names.trim_end_matches(',');
        let names: BTreeSet<String> = match names {
            "" => BTreeSet::new(),
            names => names.split(',').map(str::to_lowercase).collect(),
        };
        let known = [&INFO[..], &EVENTS, &MEMORY, &[VERSION, FUSION]].concat();
        let known: BTreeSet<&str> = known.into_iter().map(short).collect();
        let is_unknown = |name: &&String| !known.contains(name.as_str());
        let unknown: BTreeSet<String> = names.iter().filter(is_unknown).cloned().collect();
        if unknown.is_empty() {
            Ok(Self { names, options })
        } else {
            Err(unknown)
        }
    }

    fn has(&self, option: &str) -> bool {
        self.options.contains(option)
    }

    fn wants(&self, path: &str) -> bool {
        let is_left_out = MEMORY.contains(&path) && !self.has(METRICS);
        !is_left_out && (self.names.is_empty() || self.names.contains(short(path)))
    }

    /// `told` as it is shown: only what is asked for, and in the way that it is.
    fn shown(&self, told: Map<String, Value>) -> Value {
        let mut shown = Map::new();
        for (path, mut told) in told {
            if !self.wants(&path) {
                continue;
            }
            let told = if self.has(METADATA) {
                told
            } else {
                told["value"].take()
            };
            if self.has(FLAT) {
                shown.insert(path, told);
            } else {
                nest(&mut shown, &path, told);
            }
        }
        Value::Object(shown)
    }

    /// The parts of the answer: what the cluster has, by `info`, the numbers of all nodes together, and those of each of
    /// `nodes`, by its id and what it [told](crate::counts::Counts::told).
    #[must_use]
    pub fn answer(
        &self,
        info: Map<String, Value>,
        nodes: BTreeMap<String, Map<String, Value>>,
    ) -> Map<String, Value> {
        let mut answer = Map::new();
        if self.has(ABOUT) {
            answer.insert("info".to_owned(), self.shown(info));
        }
        if self.has(ALL_NODES) {
            answer.insert("all_nodes".to_owned(), self.shown(together(nodes.values())));
        }
        if self.has(NODES) {
            let nodes = nodes.into_iter().map(|(id, told)| (id, self.shown(told)));
            answer.insert("nodes".to_owned(), Value::Object(nodes.collect()));
        }
        answer
    }
}

/// Puts `value` where the dots in `path` say.
fn nest(shown: &mut Map<String, Value>, path: &str, value: Value) {
    match path.split_once('.') {
        None => {
            shown.insert(path.to_owned(), value);
        }
        Some((first, rest)) => {
            let within = shown.entry(first).or_insert_with(|| json!({}));
            if let Value::Object(within) = within {
                nest(within, rest, value);
            }
        }
    }
}

/// What the cluster has, with its `version` and how many processors of each kind are `configured`.
#[must_use]
pub fn info(version: &str, configured: &BTreeMap<&'static str, u64>) -> Map<String, Value> {
    let counts = INFO.iter().map(|&name| {
        let count = configured.get(name).copied().unwrap_or_default();
        (name, json!({"value": count, "stat_type": "info_counter"}))
    });
    let others = [
        (
            VERSION,
            json!({"value": version, "stat_type": "info_string"}),
        ),
        (FUSION, json!({"value": false, "stat_type": "info_boolean"})),
    ];
    let all = counts.chain(others);
    all.map(|(name, told)| (name.to_owned(), told)).collect()
}

/// What `nodes` say, as if they were one: the sums, and how long ago the last event of any was.
fn together<'a>(nodes: impl Iterator<Item = &'a Map<String, Value>>) -> Map<String, Value> {
    let mut all = Map::new();
    for (name, told) in nodes.flatten().filter(|(name, _)| *name != SHARE) {
        let Some(sum) = all.get_mut(name) else {
            all.insert(name.clone(), told.clone());
            continue;
        };
        for number in ["value", "trailing_interval_value"] {
            if let (Some(one), Some(other)) = (sum[number].as_u64(), told[number].as_u64()) {
                sum[number] = json!(one + other);
            }
        }
        let ago = "minutes_since_last_event";
        if let (Some(one), Some(other)) = (sum[ago].as_i64(), told[ago].as_i64()) {
            sum[ago] = json!(one.min(other));
        }
    }
    all
}

#[cfg(test)]
mod tests;
