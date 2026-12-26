//! The action `rollover`.

use serde_json::{Map, Value, json};

use super::{count_failure, message};
use crate::{
    catalog::IndexMeta,
    engine::Engine,
    ism::{
        Rollover,
        managed::{Managed, Step},
    },
    rollover::{self, Request},
};

/// The rollover action: rolls the index's `rollover_alias` over when the index is its write index and a condition is
/// met. A failure is retried on the next runs, up to the action's `retry.count`.
pub(super) fn attempt(
    engine: &Engine,
    meta: &IndexMeta,
    managed: &mut Managed,
    action: &Rollover,
    retries: u64,
    now_ms: i64,
) {
    let name = &meta.name;
    let mut step = |status: &str| {
        managed.step = Some(Step {
            name: "attempt_rollover".to_owned(),
            start_time: now_ms,
            status: status.to_owned(),
        });
    };
    if managed.rolled_over {
        step("completed");
        managed.info = message(&format!(
            "Index has already been rolled over [index={name}]"
        ));
        return;
    }
    // As in the plugin, a backing index rolls its data stream over, whatever its settings say.
    let target = meta.stream().or(meta.settings.rollover_alias.as_deref());
    let result = match target {
        None => Err(format!(
            "Missing rollover_alias index setting [index={name}]"
        )),
        Some(alias) => match engine.catalog().write_index(alias) {
            Ok(write) if write == *name => rollover::run(
                engine,
                alias,
                None,
                &Request {
                    conditions: action.conditions(),
                    create_body: Map::new(),
                },
                false,
                now_ms,
            )
            .map_err(|err| match meta.stream() {
                Some(stream) => format!(
                    "Failed to rollover data stream [data_stream={stream}]: {}",
                    err.reason
                ),
                None => format!("Failed to rollover index [index={name}]: {}", err.reason),
            }),
            _ => Err(format!(
                "Rollover alias [{alias}] does not point to [index={name}] as its write index"
            )),
        },
    };
    let conditions = conditions_info(engine, meta, action, now_ms);
    match result {
        Ok(outcome) if outcome.rolled_over => {
            step("completed");
            managed.rolled_over = true;
            managed.rollover_time = Some(now_ms);
            managed.info = message(&match meta.stream() {
                Some(stream) => format!(
                    "Successfully rolled over data stream [data_stream={stream} index={name}]"
                ),
                None => format!("Successfully rolled over index [index={name}]"),
            });
            managed.rolled_over_index_name = Some(outcome.new_index);
        }
        Ok(_) => {
            step("condition_not_met");
            managed.info = message(&format!("Pending rollover of index [index={name}]"));
        }
        Err(reason) => {
            step("failed");
            count_failure(managed, retries);
            managed.info = message(&reason);
            return;
        }
    }
    if !conditions.is_empty() {
        managed
            .info
            .insert("conditions".to_owned(), Value::Object(conditions));
    }
}

/// `info.conditions`: each given condition and the index's current value.
fn conditions_info(
    engine: &Engine,
    meta: &IndexMeta,
    action: &Rollover,
    now_ms: i64,
) -> Map<String, Value> {
    let (_, docs, bytes) = engine.stats_of(&meta.name).unwrap_or_default();
    let age = now_ms.saturating_sub(i64::try_from(meta.creation_date).unwrap_or(i64::MAX));
    let mut out = Map::new();
    let mut put = |key: &str, condition: Value, current: Value| {
        out.insert(
            key.to_owned(),
            json!({"condition": condition, "current": current}),
        );
    };
    if let Some(text) = &action.min_index_age {
        put("min_index_age", json!(text), json!(format!("{age}ms")));
    }
    if let Some(min) = action.min_doc_count {
        put("min_doc_count", json!(min), json!(docs));
    }
    if let Some(text) = &action.min_size {
        put("min_size", json!(text), json!(format!("{bytes}b")));
    }
    if let Some(text) = &action.min_primary_shard_size {
        put(
            "min_primary_shard_size",
            json!(text),
            json!(format!("{bytes}b")),
        );
    }
    out
}
