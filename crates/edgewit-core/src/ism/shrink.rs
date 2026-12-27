//! The action `shrink` of a policy (ADR 0306): a copy of the managed index with fewer shards, made by the node's own
//! `_shrink`, with the index-management plugin's step names and messages. The plugin first moves every shard to one node,
//! which Edgewit's `_shrink` does not need.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    calls::{AsUser, segment},
    managed::{Managed, Step},
    run::{count_failure, message},
    script::Script,
};
use crate::{engine::Engine, error::IndexError};

/// Checks the index and stops its writes.
pub(super) const PREPARE: &str = "attempt_move_shards_step";
/// Starts the copy.
pub(super) const START: &str = "attempt_shrink_step";
/// Waits until it has ended.
const WAIT: &str = "wait_for_shrink_step";

const NOT_PREPARED: &str = "Shrink action failed due to initial moving shards failure.";
const NOT_BLOCKED: &str = "Shrink action failed because shard settings could not be updated.";

/// The most documents that one shard may have.
const MOST_DOCS: u64 = 1 << 31;

/// Whether `docs` in `shards` are more than a shard may have.
fn is_too_full(docs: u64, shards: u32) -> bool {
    docs / u64::from(shards) > MOST_DOCS
}

/// How many shards the copy has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shards {
    /// `num_new_shards`: that many at most.
    Count(u32),
    /// `max_shard_size` in bytes: as many as keep each below it.
    Size(u64),
    /// `percentage_of_source_shards`: that part of the index's own at most.
    Share(f64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shrink {
    pub shards: Shards,
    /// The mustache template of the copy's name.
    pub target: Option<Script>,
    /// The aliases of the copy, each with its settings.
    pub aliases: Option<Vec<(String, Map<String, Value>)>>,
    /// Whether the copy takes over the aliases of the index.
    pub switches: bool,
    /// Whether an index without replicas may be shrunk.
    pub force_unsafe: Option<bool>,
}

/// The copy that the current action makes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copy {
    pub target: String,
    pub shards: u32,
    /// Whether the action stopped the writes to the index, which takes them again when the action ends.
    pub blocked: bool,
    /// The task that fills it, once it has started.
    pub task: Option<String>,
}

/// How a step ended: its name, its status and its info.
type Ended = (&'static str, &'static str, Map<String, Value>);

fn failed(step: &'static str, text: &str, cause: &str) -> Ended {
    let mut info = message(text);
    info.insert("cause".to_owned(), json!(cause));
    (step, "failed", info)
}

impl Shrink {
    pub(super) fn render(&self) -> Value {
        let mut shown = json!({"switch_aliases": self.switches});
        match self.shards {
            Shards::Count(count) => shown["num_new_shards"] = json!(count),
            Shards::Size(bytes) => {
                shown["max_shard_size"] = json!(crate::units::bytes_text(bytes));
            }
            Shards::Share(share) => shown["percentage_of_source_shards"] = json!(share),
        }
        if let Some(target) = &self.target {
            shown["target_index_name_template"] = target.render();
        }
        if let Some(aliases) = &self.aliases {
            let aliases = aliases.iter().map(|(name, settings)| {
                let mut settings = settings.clone();
                settings.entry("is_write_index").or_insert(Value::Null);
                json!({name: settings})
            });
            shown["aliases"] = aliases.collect();
        }
        if let Some(force) = self.force_unsafe {
            shown["force_unsafe"] = json!(force);
        }
        shown
    }

    /// The name of the copy of the index `name`; a template that says nothing gives the plugin's own.
    fn target(&self, name: &str, managed: &Managed) -> Result<String, IndexError> {
        let own = || format!("{name}_shrunken");
        let Some(script) = &self.target else {
            return Ok(own());
        };
        let rendered = script.text(json!({"index": name, "indexUuid": managed.uuid}))?;
        Ok(if rendered.trim().is_empty() {
            own()
        } else {
            rendered
        })
    }
}

impl Shards {
    /// How many shards a copy of an index of `own` shards and `bytes` gets: always a divisor of `own`.
    fn of(&self, own: u32, bytes: u64) -> u32 {
        let at_most = |most: u32| {
            (1..=most.min(own))
                .rev()
                .find(|count| own.is_multiple_of(*count))
        };
        match *self {
            Self::Count(count) => at_most(count),
            Self::Share(share) => at_most((share * f64::from(own)).floor().as_()),
            Self::Size(most) => {
                let least = u32::try_from(bytes.div_ceil(most)).unwrap_or(own).max(1);
                (least..=own)
                    .find(|count| own.is_multiple_of(*count))
                    .or(Some(own))
            }
        }
        .unwrap_or(1)
    }
}

/// Runs the next step of the action for the index `name`. A failed one starts again from the first on the next runs, up
/// to `retries` times.
pub(super) fn run(
    engine: &Engine,
    (name, shrink): (&str, &Shrink),
    managed: &mut Managed,
    retries: u64,
    now_ms: i64,
    api: &AsUser<'_>,
) {
    let last = managed.step.as_ref().filter(|step| step.status != "failed");
    let last = last.map(|step| (step.name.as_str(), step.status == "completed"));
    let (step, status, info) = match (last, managed.copy.clone()) {
        (Some((PREPARE, true)), Some(copy)) => start(shrink, name, copy, managed, api),
        (Some((START, true) | (WAIT, _)), Some(copy)) => {
            wait((name, engine), &copy, shrink.switches, api)
        }
        _ => prepare(engine, name, shrink, managed, api).unwrap_or_else(|why| {
            let cause = why.reason;
            failed(PREPARE, NOT_PREPARED, &cause)
        }),
    };
    let has_failed = status == "failed";
    if (has_failed || (step, status) == (WAIT, "completed"))
        && managed.copy.as_ref().is_some_and(|copy| copy.blocked)
    {
        // A block that cannot be taken away stays: `explain` tells how the copy went.
        let _ = block(&segment(name), &Value::Null, api);
    }
    if has_failed {
        managed.copy = None;
        count_failure(managed, retries);
    }
    managed.info = info;
    managed.step = Some(Step {
        name: step.to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
}

/// Checks that the index `name` can be shrunk, and stops the writes to it.
fn prepare(
    engine: &Engine,
    name: &str,
    shrink: &Shrink,
    managed: &mut Managed,
    api: &AsUser<'_>,
) -> Result<Ended, IndexError> {
    let target = shrink.target(name, managed)?;
    let path = segment(name);
    let health = match api.call("GET", &format!("/_cluster/health/{path}"), None) {
        Ok(health) => health,
        Err(refused) => return Ok(failed(PREPARE, NOT_PREPARED, &refused.reason)),
    };
    if health["status"] != "green" {
        let text = "Shrink action cannot continue as the index is not green.";
        return Ok((PREPARE, "condition_not_met", message(text)));
    }
    let catalog = engine.catalog();
    if catalog.contains(&target) {
        let why = format!("Shrink failed because {target} already exists.");
        return Ok(failed(PREPARE, &why, &why));
    }
    catalog.check_new(&target)?;
    let meta = catalog
        .get(name)
        .ok_or_else(|| IndexError::not_found(name))?;
    if meta.settings.number_of_replicas == 0 && shrink.force_unsafe != Some(true) {
        let text =
            "Shrink failed because index has no replicas and force_unsafe is not set to true.";
        return Ok((PREPARE, "failed", message(text)));
    }
    let own = meta.settings.number_of_shards;
    let stats = engine.stats_of(name)?;
    let (docs, bytes) = (stats.docs(), stats.bytes());
    let shards = shrink.shards.of(own, bytes);
    if is_too_full(docs, shards) {
        let text =
            "Shrink action failed due to too many documents on each target shard after shrink.";
        return Ok(failed(PREPARE, text, text));
    }
    let skipped = |why: &str| {
        let text = format!("Source index {why}. Skip this shrink execution.");
        Ok((WAIT, "completed", message(&text)))
    };
    if own == 1 {
        return skipped("only has one primary shard");
    }
    if own == shards {
        return skipped("already has target number of shards");
    }
    let blocked = !meta.settings.blocks.stops_writes();
    if blocked && let Err(refused) = block(&path, &json!(true), api) {
        return Ok(failed(PREPARE, NOT_BLOCKED, &refused));
    }
    let text = format!("The index takes no more writes and can be shrunk to {target}.");
    managed.copy = Some(Copy {
        target,
        shards,
        blocked,
        task: None,
    });
    Ok((PREPARE, "completed", message(&text)))
}

/// Starts the task that makes the copy.
fn start(
    shrink: &Shrink,
    name: &str,
    copy: Copy,
    managed: &mut Managed,
    api: &AsUser<'_>,
) -> Ended {
    let mut body = json!({"settings": {"index.number_of_shards": copy.shards}});
    if let Some(aliases) = &shrink.aliases {
        body["aliases"] = Value::Object(
            aliases
                .iter()
                .map(|(name, settings)| (name.clone(), json!(settings)))
                .collect(),
        );
    }
    let target = &copy.target;
    let path = format!(
        "/{}/_shrink/{}?wait_for_completion=false",
        segment(name),
        segment(target)
    );
    match api.call("POST", &path, Some(&body)) {
        Ok(answer) => {
            let text = format!("Shrink started. {target} currently being populated.");
            managed.copy = Some(Copy {
                task: answer["task"].as_str().map(str::to_owned),
                ..copy
            });
            (START, "completed", message(&text))
        }
        Err(refused) => failed(
            START,
            "Shrink failed when sending shrink request.",
            &refused.reason,
        ),
    }
}

/// Asks whether the task has made the copy, and gives it the aliases of the index `name` when it has.
fn wait((name, engine): (&str, &Engine), copy: &Copy, switches: bool, api: &AsUser<'_>) -> Ended {
    let target = &copy.target;
    let ended = |cause: &str| {
        let text = format!("Shrink failed while waiting for {target} shards to start.");
        failed(WAIT, &text, cause)
    };
    let task = copy.task.as_deref().unwrap_or_default();
    let task = match api.call("GET", &format!("/_tasks/{}", segment(task)), None) {
        Ok(task) => task,
        // The node that made the copy has started again since. A copy that is not whole has a read block.
        Err(refused) if refused.status == 404 => {
            let made = engine.catalog().get(target);
            if made.is_some_and(|made| !made.settings.blocks.stops_reads()) {
                json!({"completed": true})
            } else {
                let _ = api.call("DELETE", &format!("/{}", segment(target)), None);
                return ended("The node stopped before the copy was made.");
            }
        }
        Err(refused) => return ended(&refused.reason),
    };
    if task["completed"] != true {
        let text = format!("Shrink delayed because {target} shards not in started state.");
        return (WAIT, "condition_not_met", message(&text));
    }
    if let Some(why) = task["error"]["reason"].as_str() {
        return ended(why);
    }
    if switches && let Err(why) = switch(engine, name, target, api) {
        return failed(WAIT, "Shrink failed due to aliases switch failure.", &why);
    }
    (WAIT, "completed", message("Shrink finished successfully."))
}

/// Takes the aliases of the index `name` from it, and gives those to `target` that it does not have.
fn switch(engine: &Engine, name: &str, target: &str, api: &AsUser<'_>) -> Result<(), String> {
    let catalog = engine.catalog();
    let (Some(from), Some(to)) = (catalog.get(name), catalog.get(target)) else {
        return Err(IndexError::not_found(target).reason);
    };
    let mut actions = Vec::new();
    for (alias, settings) in &from.aliases {
        actions.push(json!({"remove": {"index": name, "alias": alias}}));
        if !to.aliases.contains_key(alias) {
            let mut add = json!({"index": target, "alias": alias});
            if let (Some(add), Some(settings)) = (add.as_object_mut(), json!(settings).as_object())
            {
                let given = settings.iter().filter(|(_, value)| !value.is_null());
                add.extend(given.map(|(key, value)| (key.clone(), value.clone())));
            }
            actions.push(json!({"add": add}));
        }
    }
    if actions.is_empty() {
        return Ok(());
    }
    api.call("POST", "/_aliases", Some(&json!({"actions": actions})))
        .map(|_| ())
        .map_err(|refused| refused.reason)
}

/// Sets or takes away the block of the writes to the index at `path`.
fn block(path: &str, on: &Value, api: &AsUser<'_>) -> Result<(), String> {
    let body = json!({"index.blocks.write": on});
    api.call("PUT", &format!("/{path}/_settings"), Some(&body))
        .map(|_| ())
        .map_err(|refused| refused.reason)
}

/// What `explain` shows of the copy.
pub(super) fn properties(copy: &Copy) -> Value {
    json!({"shrink_action_properties": {
        "target_index_name": copy.target,
        "target_num_shards": copy.shards,
    }})
}

#[cfg(test)]
mod tests;
