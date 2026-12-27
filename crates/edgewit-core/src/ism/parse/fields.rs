//! The bodies of the actions that take nothing or one whole number (ADR 0152).

use super::{ActionKind, bodies, invalid, invalid_field};
use crate::{error::IndexError, json_tree::Node, search::given};

/// An action's one field, a whole number of at least `least`.
pub(super) struct Number {
    name: &'static str,
    /// The plugin's name of the action's body.
    config: &'static str,
    missing: &'static str,
    least: i64,
    /// The refusal of a smaller number.
    small: &'static str,
}

pub(super) const REPLICAS: Number = Number {
    name: "number_of_replicas",
    config: "ReplicaCountActionConfig",
    missing: "number_of_replicas is null",
    least: 0,
    small: "ReplicaCountAction number_of_replicas value must be a non-negative number",
};

pub(super) const PRIORITY: Number = Number {
    name: "priority",
    config: "IndexPriorityActionConfig",
    missing: "priority is null",
    least: 0,
    small: "IndexPriorityAction index_priority value must be a non-negative number",
};

pub(super) const SEGMENTS: Number = Number {
    name: "max_num_segments",
    config: "ForceMergeActionConfig",
    missing: "ForceMergeActionConfig maxNumSegments is null",
    least: 1,
    small: "Force merge {max_num_segments} must be greater than 0",
};

impl Number {
    pub(super) fn parse(&self, body: &Node) -> Result<u32, IndexError> {
        let mut number = None;
        for field in bodies::object(body)? {
            if field.name != self.name {
                return Err(invalid_field(&field.name, self.config));
            }
            number = Some(given::int(&field.value)?);
        }
        let number = number.ok_or_else(|| invalid(self.missing))?;
        if i64::from(number) < self.least {
            return Err(invalid(self.small));
        }
        u32::try_from(number).map_err(|_| invalid(self.small))
    }
}

/// `kind`, whose `body` must be an empty object.
pub(super) fn nothing(body: &Node, kind: ActionKind) -> Result<ActionKind, IndexError> {
    match bodies::object(body)?.first() {
        None => Ok(kind),
        Some(field) => Err(bodies::mistaken("END_OBJECT", "FIELD_NAME", field.pos)),
    }
}
