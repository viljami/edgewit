//! The condition of a transition.

use serde_json::json;

use super::{bodies, budget, count, invalid, invalid_field, size, time};
use crate::{
    error::IndexError,
    ism::condition::{Condition, Times},
    json_tree::{Kind, Node},
    search::{given, params::text},
};

/// Reads the object `conditions`, which has at most one of them.
pub(super) fn read(conditions: &Node) -> Result<Condition, IndexError> {
    let fields = conditions.fields().unwrap_or_default();
    if fields.len() > 1 {
        return Err(invalid("Cannot provide more than one Transition condition"));
    }
    let Some(field) = fields.first() else {
        return Ok(Condition::Always);
    };
    let (key, node, value) = (field.name.as_str(), &field.value, &field.value.to_value());
    Ok(match key {
        "min_index_age" => Condition::MinIndexAge(time(key, value)?),
        "min_doc_count" => Condition::MinDocCount(count(value)?),
        "min_size" => Condition::MinSize(size(key, value)?),
        "min_rollover_age" => Condition::MinRolloverAge(time(key, value)?),
        "min_state_age" => Condition::MinStateAge(time(key, &json!(text(node)?))?),
        "no_alias" => Condition::NoAlias(given::flag(node)?),
        "cron" => Condition::Cron(times(node)?),
        "max_total_size" => Condition::MaxTotalSize(size(key, value)?),
        "min_free_disk" => Condition::MinFreeDisk(budget::free(key, value)?),
        _ => return Err(invalid_field(key, "Conditions")),
    })
}

/// Reads a schedule of OpenSearch's job scheduler: `{"cron": {"expression", "timezone"}}`.
fn times(node: &Node) -> Result<Times, IndexError> {
    let kinds = bodies::object(node)?;
    let Some(kind) = kinds.first() else {
        return Err(invalid("Invalid schedule document object."));
    };
    match kind.name.as_str() {
        "cron" => {}
        "interval" => {
            // OpenSearch takes one and then never leaves the state.
            return Err(invalid("The condition [cron] takes no interval schedule"));
        }
        other => return Err(invalid(format!("Unknown schedule type {other}"))),
    }
    if matches!(kind.value.kind, Kind::Array(_)) {
        return Err(invalid("Unknown cron field cron"));
    }
    let (mut expression, mut timezone, mut delay) = (None, None, None);
    for field in bodies::object(&kind.value)? {
        match field.name.as_str() {
            "expression" => expression = Some(text(&field.value)?),
            "timezone" => timezone = Some(text(&field.value)?),
            "schedule_delay" => delay = Some(given::int(&field.value)?.into()),
            other => return Err(invalid(format!("Unknown cron field {other}"))),
        }
    }
    let times = Times {
        expression: expression.ok_or_else(|| invalid("Expression must not be null"))?,
        timezone: timezone.ok_or_else(|| invalid("A cron schedule needs a timezone"))?,
        delay,
    };
    let parts = times.expression.split_whitespace().count();
    if parts != 5 {
        return Err(invalid(format!(
            "Cron expression contains {parts} parts but we expect one of [5]"
        )));
    }
    times.next_after(0).map_err(invalid)?;
    Ok(times)
}
