//! The share of the node's resources that the searches of a group may use together.

use std::collections::BTreeMap;

use edgewit_core::error::IndexError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a group may be limited in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    Cpu,
    Memory,
    /// Memory outside the Java heap. It is kept and shown, and limits nothing, as in OpenSearch.
    NativeMemory,
}

impl Resource {
    /// The resources whose use is measured.
    pub const MEASURED: [Self; 2] = [Self::Cpu, Self::Memory];

    fn named(name: &str) -> Option<Self> {
        [Self::Cpu, Self::Memory, Self::NativeMemory]
            .into_iter()
            .find(|resource| resource.name() == name)
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::NativeMemory => "native_memory",
        }
    }
}

/// The share of each limited resource, over 0 and up to 1.
pub type Limits = BTreeMap<Resource, f64>;

/// The limits that `value`, `resource_limits` of a request, says.
///
/// # Errors
///
/// OpenSearch's 400 for an unknown resource and for a share that is none.
pub fn read(value: &Value) -> Result<Limits, IndexError> {
    let unreadable = || {
        IndexError::illegal_argument("parsing error encountered for the field 'resource_limits'")
    };
    let shares = value.as_object().ok_or_else(unreadable)?;
    shares
        .iter()
        .map(|(name, share)| {
            let resource = Resource::named(name).ok_or_else(|| {
                IndexError::illegal_argument(format!("Unknown resource type: [{name}]"))
            })?;
            let share = match share {
                Value::Number(number) => number.as_f64().ok_or_else(unreadable)?,
                Value::String(text) => text
                    .trim()
                    .parse()
                    .map_err(|_| IndexError::number_format(text))?,
                _ => return Err(unreadable()),
            };
            if share > 0.0 && share <= 1.0 {
                Ok((resource, share))
            } else {
                Err(IndexError::illegal_argument(
                    "resource value should be greater than 0 and less or equal to 1.0",
                ))
            }
        })
        .collect()
}

/// Refuses `limits` that take more than everything together with those of the `others`.
///
/// # Errors
///
/// OpenSearch's 400 that names the resource.
pub fn check_total<'a>(
    limits: &Limits,
    others: &(impl Iterator<Item = &'a Limits> + Clone),
) -> Result<(), IndexError> {
    for (resource, share) in limits {
        let taken = others.clone().filter_map(|other| other.get(resource));
        let total = taken.fold(*share, |total, share| total + share);
        if total > 1.0 {
            return Err(IndexError::illegal_argument(format!(
                "Total resource allocation for {} will go above the max limit of 1.0.",
                resource.name()
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
