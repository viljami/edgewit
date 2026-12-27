//! The condition of a transition.

use super::{bodies, budget, count, invalid, invalid_field, size, time};
use crate::{
    error::IndexError,
    ism::condition::{Condition, Times},
    json_tree::{Kind, Node},
    search::{given, params::text},
};

/// Reads the object `conditions`, which has at most one of them.
pub(super) fn read(conditions: &Node) -> Result<Condition, IndexError> {
    let fields = bodies::object(conditions)?;
    if fields.len() > 1 {
        return Err(invalid("Cannot provide more than one Transition condition"));
    }
    let Some(field) = fields.first() else {
        return Ok(Condition::Always);
    };
    let (key, node) = (field.name.as_str(), &field.value);
    Ok(match key {
        "min_index_age" => Condition::MinIndexAge(time(key, node)?),
        "min_doc_count" => {
            let refusal = "Transition doc count condition must be greater than 0";
            Condition::MinDocCount(count(node, 1, refusal)?)
        }
        "min_size" => {
            let refusal = "Transition size condition must be greater than 0";
            Condition::MinSize(size(key, node, refusal)?)
        }
        "min_rollover_age" => Condition::MinRolloverAge(time(key, node)?),
        "min_state_age" => Condition::MinStateAge(time(key, node)?),
        "no_alias" => Condition::NoAlias(given::flag(node)?),
        "cron" => Condition::Cron(times(node)?),
        "max_total_size" => {
            let refusal = "Transition total size condition must be greater than 0";
            Condition::MaxTotalSize(size(key, node, refusal)?)
        }
        "min_free_disk" => Condition::MinFreeDisk(budget::free(key, &node.to_value())?),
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
