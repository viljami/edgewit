//! How the models of a node are doing (ADR 0371): `_plugins/_ml/profile` shows those that it can call, how long their
//! last calls took, and the tasks that are under way.

use std::collections::{BTreeSet, VecDeque};

use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    fields::{Fields, flag, object},
    model::Model,
    stats::texts,
};

/// How many calls of a model are looked at: the last ones.
const LAST: usize = 100;

/// Which part of the path names what is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Everything,
    Models,
    Tasks,
}

/// Models or tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Chosen {
    all: bool,
    ids: BTreeSet<String>,
}

impl Chosen {
    fn of(ids: Option<&str>) -> Self {
        let ids: BTreeSet<_> = ids
            .unwrap_or_default()
            .split(',')
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        Self {
            all: ids.is_empty(),
            ids,
        }
    }

    fn has(&self, id: &str) -> bool {
        self.all || self.ids.contains(id)
    }
}

/// What a request wants to know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    models: Chosen,
    tasks: Chosen,
    /// The nodes that are to answer.
    pub nodes: Vec<String>,
}

impl Asked {
    /// What a path asks for: all of `what`, or those with `ids`, which have commas between them.
    #[must_use]
    pub fn named(what: What, ids: Option<&str>) -> Self {
        let mut asked = Self::default();
        if what != What::Tasks {
            asked.models = Chosen::of(ids);
        }
        if what != What::Models {
            asked.tasks = Chosen::of(ids);
        }
        asked
    }

    /// What a body asks for.
    ///
    /// # Errors
    ///
    /// Something in it has another type.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "profile")?;
        let chosen = |ids: &str, all: &str| {
            Ok::<_, Refusal>(Chosen {
                all: flag(fields, all)?.unwrap_or_default(),
                ids: texts(fields, ids)?.into_iter().collect(),
            })
        };
        Ok(Self {
            models: chosen("model_ids", "return_all_models")?,
            tasks: chosen("task_ids", "return_all_tasks")?,
            nodes: texts(fields, "node_ids")?,
        })
    }

    #[must_use]
    pub fn wants_model(&self, id: &str) -> bool {
        self.models.has(id)
    }

    #[must_use]
    pub fn wants_task(&self, id: &str) -> bool {
        self.tasks.has(id)
    }
}

/// How long the last calls took, in milliseconds.
#[derive(Debug, Clone, Default, PartialEq)]
struct Lasts(VecDeque<f64>);

impl Lasts {
    fn add(&mut self, millis: f64) {
        if self.0.len() == LAST {
            self.0.pop_front();
        }
        self.0.push_back(millis);
    }

    /// Nothing without a call.
    fn show(&self) -> Option<Value> {
        let mut sorted: Vec<f64> = self.0.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        let (min, max) = (sorted.first()?, sorted.last()?);
        let count = u32::try_from(sorted.len()).unwrap_or(u32::MAX);
        Some(json!({
            "count": count,
            "max": max,
            "min": min,
            "average": sorted.iter().sum::<f64>() / f64::from(count),
            "p50": percentile(&sorted, 50),
            "p90": percentile(&sorted, 90),
            "p99": percentile(&sorted, 99),
        }))
    }
}

/// The value below which `percent` of `sorted` are, between two of them if it has to be.
fn percentile(sorted: &[f64], percent: usize) -> f64 {
    let steps = sorted.len().saturating_sub(1) * percent;
    let at = |index: usize| sorted.get(index).or(sorted.last()).copied();
    let below = at(steps / 100).unwrap_or_default();
    let above = at(steps / 100 + 1).unwrap_or_default();
    let part = u32::try_from(steps % 100).unwrap_or_default();
    below + (above - below) * f64::from(part) / 100.0
}

/// How long the calls of a model took since it was deployed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Times {
    /// When the model was deployed that these are about.
    since: Option<i64>,
    /// What the model itself took, when it answered.
    calls: Lasts,
    /// What whole requests took, failed ones too.
    requests: Lasts,
}

impl Times {
    /// Whether nobody called the model.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.requests.0.is_empty()
    }

    /// Adds a request to a model that was deployed at `since`: what it took, and what of it the model took if it answered.
    pub fn add(&mut self, since: Option<i64>, request: f64, call: Option<f64>) {
        if self.since != since {
            *self = Self {
                since,
                ..Self::default()
            };
        }
        self.requests.add(request);
        if let Some(call) = call {
            self.calls.add(call);
        }
    }

    /// `model` as a node shows it that is called `node` and has it in `bytes` of its memory.
    #[must_use]
    pub fn show(&self, model: &Model, node: &str, bytes: Option<usize>) -> Value {
        let nodes = if model.nodes.is_empty() {
            vec![node.to_owned()]
        } else {
            model.nodes.clone()
        };
        let mut shown = json!({
            "model_state": model.model_state,
            "target_worker_nodes": nodes,
            "worker_nodes": nodes,
        });
        if self.since == model.last_deployed_time {
            for (name, lasts) in [
                ("model_inference_stats", &self.calls),
                ("predict_request_stats", &self.requests),
            ] {
                if let Some(lasts) = lasts.show() {
                    shown[name] = lasts;
                }
            }
        }
        if let Some(bytes) = bytes {
            shown["memory_size_estimation_cpu"] = json!(bytes);
        }
        shown
    }
}

/// What the node `node` says of its `models` and `tasks`; `None` when there is nothing to say.
#[must_use]
pub fn by_node(node: &str, models: Fields, tasks: Fields) -> Option<Value> {
    let parts = [("tasks", tasks), ("models", models)];
    let parts = parts.into_iter().filter(|(_, part)| !part.is_empty());
    let shown: Fields = parts
        .map(|(name, part)| (name.to_owned(), part.into()))
        .collect();
    (!shown.is_empty()).then(|| json!({"nodes": {node: shown}}))
}

/// The same with the models first, and under each what the node `node` says of it. A task goes with its model.
#[must_use]
pub fn by_model(node: &str, models: Fields, tasks: Fields) -> Option<Value> {
    if models.is_empty() && tasks.is_empty() {
        return None;
    }
    let mut shown = Map::new();
    for (id, mut model) in models {
        let mut entry = Map::new();
        if let Some(fields) = model.as_object_mut() {
            for name in ["target_worker_nodes", "worker_nodes"] {
                entry.extend(fields.remove(name).map(|nodes| (name.to_owned(), nodes)));
            }
        }
        entry.insert("nodes".to_owned(), json!({node: model}));
        shown.insert(id, entry.into());
    }
    for (id, task) in tasks {
        let Some(model) = task["model_id"].as_str() else {
            continue;
        };
        let entry = shown.entry(model.to_owned()).or_insert_with(|| json!({}));
        entry["tasks"][id] = task;
    }
    Some(json!({"models": shown}))
}

#[cfg(test)]
mod tests;
