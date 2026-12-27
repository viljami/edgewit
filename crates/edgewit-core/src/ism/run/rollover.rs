//! The action `rollover`.

use serde_json::{Map, Value, json};

use super::{count_failure, message};
use crate::{
    alias::Alias,
    catalog::IndexMeta,
    engine::Engine,
    error::IndexError,
    ism::{
        Rollover,
        managed::{Managed, Step},
    },
    rollover::{self, Request},
};

/// How a run ends: the step's status, and what `explain` tells of it.
type Ended = (&'static str, Map<String, Value>);

/// The rollover action: rolls the index's `rollover_alias` over when the index is its write index and it is due. A
/// failure is retried on the next runs, up to the action's `retry.count`.
pub(super) fn attempt(
    engine: &Engine,
    meta: &IndexMeta,
    managed: &mut Managed,
    action: &Rollover,
    retries: u64,
    now_ms: i64,
) {
    let (status, info) = ended(engine, meta, managed, action, now_ms);
    managed.step = Some(Step {
        name: "attempt_rollover".to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
    if status == "failed" {
        count_failure(managed, retries);
    }
    managed.info = info;
}

fn ended(
    engine: &Engine,
    meta: &IndexMeta,
    managed: &mut Managed,
    action: &Rollover,
    now_ms: i64,
) -> Ended {
    let name = &meta.name;
    if meta.settings.rollover_skip == Some(true) {
        let skipped = format!("Skipped rollover action for [index={name}]");
        managed.rolled_over = true;
        return ("completed", message(&skipped));
    }
    // As in the plugin, a backing index rolls its data stream over, whatever its settings say.
    let stream = meta.stream();
    let Some(target) = stream.or(meta.settings.rollover_alias.as_deref()) else {
        let missing = format!("Missing rollover_alias index setting [index={name}]");
        return ("failed", message(&missing));
    };
    if managed.rolled_over {
        let done = format!(
            "This index has already been rolled over using this alias, treating as a success [index={name}, \
             alias={target}]"
        );
        return copied(engine, meta, managed, action).unwrap_or(("completed", message(&done)));
    }
    let writes = engine.catalog().write_index(target);
    if writes.is_ok_and(|writes| writes == *name) {
        due(engine, meta, managed, action, target, now_ms)
    } else {
        let other = format!("Missing alias or not the write index when rollover [index={name}]");
        ("failed", message(&other))
    }
}

fn failed(what: &str, err: &IndexError) -> Map<String, Value> {
    let mut info = message(what);
    info.insert("cause".to_owned(), json!(err.reason));
    info
}

/// Rolls `target`, whose write index is `meta`, over when the conditions say so.
fn due(
    engine: &Engine,
    meta: &IndexMeta,
    managed: &mut Managed,
    action: &Rollover,
    target: &str,
    now_ms: i64,
) -> Ended {
    let name = &meta.name;
    let stats = match engine.stats_of(name) {
        Ok(stats) => stats,
        Err(err) => {
            let what = format!("Failed to evaluate conditions for rollover [index={name}]");
            return ("failed", failed(&what, &err));
        }
    };
    if action.prevent_empty_rollover && stats.docs() == 0 {
        let mut info = message(&format!(
            "Rollover prevented: index is empty (0 documents) [index={name}]"
        ));
        info.insert(
            "conditions".to_owned(),
            json!({"prevent_empty_rollover": {"condition": "index must have at least 1 document", "current": 0}}),
        );
        return ("condition_not_met", info);
    }
    let (due, conditions) = action.judge(&stats, u64::try_from(now_ms).unwrap_or(0));
    let with_conditions = |mut info: Map<String, Value>| {
        if conditions != json!({}) {
            info.insert("conditions".to_owned(), conditions.clone());
        }
        info
    };
    if !due {
        let pending = message(&format!("Pending rollover of index [index={name}]"));
        return ("condition_not_met", with_conditions(pending));
    }
    let stream = meta.stream();
    let outcome = match rollover::run(engine, target, None, &Request::default(), false, now_ms) {
        Ok(outcome) => outcome,
        Err(err) => {
            let what = match stream {
                Some(stream) => format!("Failed to rollover data stream [data_stream={stream}]"),
                None => format!("Failed to rollover index [index={name}]"),
            };
            return ("failed", failed(&what, &err));
        }
    };
    managed.rolled_over = true;
    managed.rollover_time = Some(now_ms);
    managed.rolled_over_index_name = Some(outcome.new_index);
    let done = match stream {
        Some(stream) => {
            format!("Successfully rolled over data stream [data_stream={stream} index={name}]")
        }
        None => format!("Successfully rolled over index [index={name}]"),
    };
    let ended = copied(engine, meta, managed, action).unwrap_or(("completed", message(&done)));
    (ended.0, with_conditions(ended.1))
}

/// Gives the new index the aliases of the old one, `meta`; `None` when the action does not ask for it.
fn copied(
    engine: &Engine,
    meta: &IndexMeta,
    managed: &Managed,
    action: &Rollover,
) -> Option<Ended> {
    if !action.copy_alias {
        return None;
    }
    let old = &meta.name;
    let Some(new) = &managed.rolled_over_index_name else {
        let lost = format!(
            "Successfully rolled over [index={old}] but ISM cannot find rolled over index from metadata to copy \
             aliases to, please manually copy"
        );
        return Some(("completed", message(&lost)));
    };
    let copied = engine.catalog().transact(|indices| {
        let aliases = indices
            .get(old)
            .map(|meta| meta.aliases.clone())
            .unwrap_or_default();
        let new = indices
            .get_mut(new)
            .ok_or_else(|| IndexError::not_found(new))?;
        let any = !aliases.is_empty();
        for (name, alias) in aliases {
            // Which index an alias writes to is settled by the rollover.
            let is_write_index = new
                .aliases
                .get(&name)
                .and_then(|alias| alias.is_write_index);
            let alias = Alias {
                is_write_index,
                ..alias
            };
            new.aliases.insert(name, alias);
        }
        Ok(any)
    });
    Some(match copied {
        Ok(true) => {
            let done = format!(
                "Successfully rolled over and copied alias from [index={old}] to [index={new}]"
            );
            ("completed", message(&done))
        }
        Ok(false) => {
            let done = format!(
                "Successfully rolled over index [index={old}] to [index={new}], no additional aliases to copy"
            );
            ("completed", message(&done))
        }
        Err(err) => {
            let what = format!(
                "Successfully rolled over but failed to copy alias from [index={old}] to [index={new}]"
            );
            ("failed", failed(&what, &err))
        }
    })
}
