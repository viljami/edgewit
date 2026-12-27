//! The body of the action `rollover`.

use super::{
    bodies::{self, object},
    count, invalid, invalid_field, size, time,
};
use crate::{
    error::IndexError,
    ism::rollover::{Conditions, Rollover},
    json_tree::{Field, Node},
    search::given,
};

/// What refuses a condition of nothing: `[size, shard size, documents]`.
type Refusals = [&'static str; 3];

const ALONE: Refusals = [
    "RolloverAction minSize value must be greater than 0",
    "RolloverActionConfig minPrimaryShardSize value must be greater than 0",
    "RolloverAction minDocs value must be greater than 0",
];

const IN_A_GROUP: Refusals = [
    "RolloverConditionGroup minSize value must be greater than 0",
    "RolloverConditionGroup minPrimaryShardSize value must be greater than 0",
    "RolloverConditionGroup minDocs value must be greater than 0",
];

pub(super) fn read(node: &Node) -> Result<Rollover, IndexError> {
    let mut rollover = Rollover::default();
    for field in object(node)? {
        let (key, value) = (field.name.as_str(), &field.value);
        match key {
            "copy_alias" => rollover.copy_alias = given::flag(value)?,
            "prevent_empty_rollover" => rollover.prevent_empty_rollover = given::flag(value)?,
            "any_of" => {
                let groups = bodies::list(value)?.iter().map(group);
                rollover.any_of = groups.collect::<Result<_, _>>()?;
                if rollover.any_of.is_empty() {
                    return Err(invalid(
                        "RolloverAction [any_of] must contain at least one condition group",
                    ));
                }
            }
            _ if condition(&mut rollover.conditions, field, ALONE)? => {}
            _ => return Err(invalid_field(key, "RolloverAction")),
        }
    }
    if !rollover.any_of.is_empty() && !rollover.conditions.is_empty() {
        return Err(invalid(
            "RolloverAction cannot specify both flat conditions and [any_of] groups",
        ));
    }
    Ok(rollover)
}

/// Conditions that must hold together.
fn group(node: &Node) -> Result<Conditions, IndexError> {
    let mut conditions = Conditions::default();
    for field in object(node)? {
        if !condition(&mut conditions, field, IN_A_GROUP)? {
            return Err(invalid_field(&field.name, "rollover condition group"));
        }
    }
    if conditions.is_empty() {
        return Err(invalid(
            "A rollover condition group must contain at least one condition",
        ));
    }
    Ok(conditions)
}

/// Reads `field` into `conditions`; `false` when it is none.
fn condition(
    conditions: &mut Conditions,
    field: &Field,
    [no_size, no_shard_size, no_docs]: Refusals,
) -> Result<bool, IndexError> {
    let (key, value) = (field.name.as_str(), &field.value);
    match key {
        "min_size" => conditions.min_size = Some(size(key, value, no_size)?),
        "min_primary_shard_size" => {
            conditions.min_primary_shard_size = Some(size(key, value, no_shard_size)?);
        }
        "min_doc_count" => conditions.min_doc_count = Some(count(value, 1, no_docs)?),
        "min_index_age" => conditions.min_index_age = Some(time(key, value)?),
        _ => return Ok(false),
    }
    Ok(true)
}
