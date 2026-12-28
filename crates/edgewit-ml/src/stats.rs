//! What a node counts of its models (ADR 0371): how often each was called, deployed and undeployed, and how often that
//! failed. `_plugins/_ml/stats` shows the counts, those that a request [`Asked`] for.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    fields::{Fields, object, written},
    profile::Times,
};

const LEVELS: &[&str] = &["cluster", "node", "algorithm", "model", "action"];
const OF_CLUSTER: &[&str] = &[
    "ml_model_index_status",
    "ml_connector_index_status",
    "ml_config_index_status",
    "ml_task_index_status",
    "ml_controller_index_status",
    MODELS,
    CONNECTORS,
];
const OF_NODE: &[&str] = &[
    "ml_jvm_heap_usage",
    "ml_executing_task_count",
    REQUESTS,
    FAILURES,
    "ml_deployed_model_count",
    "ml_circuit_breaker_trigger_count",
];
const OF_ACTION: &[&str] = &["ml_action_request_count", "ml_action_failure_count"];
const ACTIONS: &[&str] = &[
    "train",
    "predict",
    "train_predict",
    "execute",
    "register",
    "deploy",
    "undeploy",
    "batch_predict",
];
const ALGORITHMS: &[&str] = &[
    "linear_regression",
    "kmeans",
    "ad_libsvm",
    "sample_algo",
    "local_sample_calculator",
    "fit_rcf",
    "batch_rcf",
    "anomaly_localization",
    "rcf_summarize",
    "logistic_regression",
    "text_embedding",
    "metrics_correlation",
    "remote",
    "sparse_encoding",
    "sparse_tokenize",
    "text_similarity",
    "question_answering",
    "agent",
    "connector",
    "tool",
];

const MODELS: &str = "ml_model_count";
const CONNECTORS: &str = "ml_connector_count";
const REQUESTS: &str = "ml_request_count";
const FAILURES: &str = "ml_failure_count";

type Names = BTreeSet<String>;

/// What a request wants to know. An empty list means all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    levels: Names,
    of_cluster: Names,
    of_node: Names,
    /// The nodes that are to answer.
    pub nodes: Vec<String>,
    algorithms: Names,
    models: Names,
    actions: Names,
}

/// `name` in small letters, if it is one of `known`; `what` says what it had to be.
fn known(name: &str, known: &[&str], what: &str) -> Result<String, Refusal> {
    let name = name.to_lowercase();
    if known.contains(&name.as_str()) {
        return Ok(name);
    }
    Err(Refusal::bad(format!("Wrong {what}")))
}

/// The texts in the list `name`.
pub(crate) fn texts(fields: &Fields, name: &str) -> Result<Vec<String>, Refusal> {
    match fields.get(name) {
        None => Ok(Vec::new()),
        Some(Value::Array(values)) => Ok(values.iter().map(written).collect()),
        Some(_) => Err(Refusal {
            kind: "parsing_exception",
            ..Refusal::bad(format!("Failed to parse object: [{name}] must be a list"))
        }),
    }
}

fn wants(names: &Names, name: &str) -> bool {
    names.is_empty() || names.contains(name)
}

impl Asked {
    /// What a path asks for: the numbers `names`, with commas between them, or everything.
    ///
    /// # Errors
    ///
    /// There is no such number.
    pub fn named(names: Option<&str>) -> Result<Self, Refusal> {
        let mut asked = Self::default();
        let names = names.unwrap_or_default().split(',');
        for name in names.filter(|name| !name.is_empty()) {
            if let Ok(name) = known(name, OF_NODE, "") {
                asked.of_node.insert(name);
                asked.levels.insert("node".to_owned());
            } else {
                let name = known(name, OF_CLUSTER, "ML cluster level stat")?;
                asked.of_cluster.insert(name);
                asked.levels.insert("cluster".to_owned());
            }
        }
        if asked.levels.is_empty() {
            asked.levels = LEVELS.iter().map(|&level| level.to_owned()).collect();
        }
        Ok(asked)
    }

    /// What a body asks for.
    ///
    /// # Errors
    ///
    /// It names something that there is not.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "stats")?;
        let names = |field: &str, all: &[&str], what: &str| {
            let texts = texts(fields, field)?;
            let names = texts.iter().map(|name| known(name, all, what));
            names.collect::<Result<Names, _>>()
        };
        let asked = Self {
            levels: names("target_stat_levels", LEVELS, "ML stat level")?,
            of_cluster: names("cluster_level_stats", OF_CLUSTER, "ML cluster level stat")?,
            of_node: names("node_level_stats", OF_NODE, "ML node level stat")?,
            nodes: texts(fields, "node_ids")?,
            algorithms: names("algorithms", ALGORITHMS, "function name")?,
            models: texts(fields, "models")?.into_iter().collect(),
            actions: names("actions", ACTIONS, "action name")?,
        };
        // OpenSearch checks these names too, and then shows both numbers of an action whatever they are.
        names("action_level_stats", OF_ACTION, "ML action level stat")?;
        Ok(asked)
    }

    fn is_about(&self, levels: &[&str]) -> bool {
        levels.iter().any(|level| self.levels.contains(*level))
    }

    /// Whether the nodes have to say something.
    #[must_use]
    pub fn asks_nodes(&self) -> bool {
        self.levels.is_empty() || self.is_about(&LEVELS[1..])
    }

    /// Those of `numbers` of the cluster that are asked for.
    #[must_use]
    pub fn of_cluster(&self, mut numbers: Fields) -> Fields {
        // Whoever asks for the number of models also gets that of the connectors, as in OpenSearch.
        let wanted = |name: &str| {
            wants(&self.of_cluster, name)
                || (name == CONNECTORS && self.of_cluster.contains(MODELS))
        };
        numbers.retain(|name, _| self.is_about(&["cluster"]) && wanted(name));
        numbers
    }
}

/// How often something was done, and how often it failed.
#[derive(Debug, Clone, Copy, Default)]
struct Count {
    all: u64,
    failed: u64,
}

impl Count {
    fn show(self) -> Value {
        let mut shown = json!({"ml_action_request_count": self.all});
        if self.failed > 0 {
            shown["ml_action_failure_count"] = json!(self.failed);
        }
        shown
    }
}

/// The counts by action.
type Actions = BTreeMap<&'static str, Count>;

#[derive(Debug, Default)]
struct Counted {
    algorithms: BTreeMap<String, Actions>,
    models: BTreeMap<String, Actions>,
    times: BTreeMap<String, Times>,
}

/// What a node counts, from its start on.
#[derive(Debug, Default)]
pub struct Counts {
    counted: Mutex<Counted>,
    running: AtomicUsize,
}

/// Something that is being done; it is over when this is dropped.
#[derive(Debug)]
pub struct Running<'a>(&'a AtomicUsize);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// What a node knows about itself beside its counts.
#[derive(Debug, Clone, Copy, Default)]
pub struct Now {
    /// The tasks that it works on beside the requests.
    pub tasks: usize,
    /// The models that it can call at once.
    pub models: usize,
}

impl Counts {
    fn held(&self) -> MutexGuard<'_, Counted> {
        self.counted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begins something that a node says it is doing until the answer is dropped.
    #[must_use]
    pub fn begin(&self) -> Running<'_> {
        self.running.fetch_add(1, Ordering::Relaxed);
        Running(&self.running)
    }

    /// Counts an `action` with the function `algorithm`, and with `model` if it is about one, which failed or not.
    pub fn count(&self, algorithm: &str, model: Option<&str>, action: &'static str, failed: bool) {
        let mut held = self.held();
        let counted = &mut *held;
        let add = |actions: &mut Actions| {
            let count = actions.entry(action).or_default();
            count.all += 1;
            count.failed += u64::from(failed);
        };
        add(counted
            .algorithms
            .entry(algorithm.to_lowercase())
            .or_default());
        if let Some(model) = model {
            add(counted.models.entry(model.to_owned()).or_default());
        }
    }

    /// Changes how long the calls of `model` took.
    pub fn time(&self, model: &str, change: impl FnOnce(&mut Times)) {
        change(self.held().times.entry(model.to_owned()).or_default());
    }

    /// How long the calls of `model` took.
    #[must_use]
    pub fn times(&self, model: &str) -> Times {
        self.held().times.get(model).cloned().unwrap_or_default()
    }

    /// Forgets the models that `is_there` does not know.
    pub fn keep(&self, is_there: impl Fn(&str) -> bool) {
        let mut counted = self.held();
        counted.models.retain(|id, _| is_there(id));
        counted.times.retain(|id, _| is_there(id));
    }

    /// What `asked` wants to know of this node; `None` when there is nothing to say.
    #[must_use]
    pub fn show(&self, asked: &Asked, now: Now) -> Option<Value> {
        let counted = self.held();
        let mut shown = Map::new();
        if asked.is_about(&["node"]) {
            let sum = |of: fn(&Count) -> u64| {
                let counts = counted.algorithms.values().flat_map(BTreeMap::values);
                counts.map(of).sum::<u64>()
            };
            let running = self.running.load(Ordering::Relaxed);
            let numbers = [
                ("ml_executing_task_count", json!(now.tasks + running)),
                (REQUESTS, json!(sum(|count| count.all))),
                (FAILURES, json!(sum(|count| count.failed))),
                ("ml_deployed_model_count", json!(now.models)),
                ("ml_circuit_breaker_trigger_count", json!(0)),
            ];
            let wanted = numbers
                .into_iter()
                .filter(|(name, _)| wants(&asked.of_node, name));
            shown.extend(wanted.map(|(name, number)| (name.to_owned(), number)));
        }
        let list = |counted: &BTreeMap<String, Actions>, names: &Names| {
            let of_one = |actions: &Actions| {
                let actions = actions.iter();
                let wanted = actions.filter(|(action, _)| wants(&asked.actions, action));
                wanted
                    .map(|(action, count)| ((*action).to_owned(), count.show()))
                    .collect::<Fields>()
            };
            let wanted = counted.iter().filter(|(name, _)| wants(names, name));
            wanted
                .map(|(name, actions)| (name.clone(), of_one(actions).into()))
                .collect::<Fields>()
        };
        let algorithms = if asked.is_about(&["algorithm", "action"]) {
            list(&counted.algorithms, &asked.algorithms)
        } else {
            Map::new()
        };
        let models = list(&counted.models, &asked.models);
        if shown.is_empty() && algorithms.is_empty() && models.is_empty() {
            return None;
        }
        shown.insert("algorithms".to_owned(), algorithms.into());
        shown.insert("models".to_owned(), models.into());
        Some(shown.into())
    }
}

#[cfg(test)]
mod tests;
