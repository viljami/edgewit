//! One group of searches.

use edgewit_core::error::IndexError;
use serde::{Deserialize, Serialize};

use crate::{asked::Asked, limits::Limits, search_settings::Settings, throttling::Throttling};

/// What happens to the searches of a group that is past its limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// They are stopped and refused only while the node has too much to do.
    Soft,
    /// They are stopped and refused.
    Enforced,
    /// Nothing; it is only counted.
    Monitor,
}

impl Mode {
    pub(crate) fn named(name: &str) -> Result<Self, IndexError> {
        match name.to_ascii_lowercase().as_str() {
            "soft" => Ok(Self::Soft),
            "enforced" => Ok(Self::Enforced),
            "monitor" => Ok(Self::Monitor),
            _ => Err(IndexError::illegal_argument(format!(
                "Invalid value for WorkloadGroupMode: {name}"
            ))),
        }
    }

    /// The name in OpenSearch's messages.
    #[must_use]
    pub const fn shouted(self) -> &'static str {
        match self {
            Self::Soft => "SOFT",
            Self::Enforced => "ENFORCED",
            Self::Monitor => "MONITOR",
        }
    }
}

/// A group, as it is stored and as the API shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    #[serde(rename = "_id")]
    pub id: String,
    pub name: String,
    #[serde(rename = "resiliency_mode")]
    pub mode: Mode,
    #[serde(rename = "resource_limits")]
    pub limits: Limits,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default, skip_serializing_if = "Throttling::is_empty")]
    pub throttling: Throttling,
    /// When it was made or last changed, in epoch milliseconds.
    pub updated_at: i64,
}

/// The most characters of a name.
const NAME: usize = 50;

/// Refuses a name that no group can have.
///
/// # Errors
///
/// OpenSearch's 400.
pub fn check_name(name: &str) -> Result<(), IndexError> {
    if name.is_empty() || name.encode_utf16().count() > NAME {
        return Err(IndexError::illegal_argument(
            "WorkloadGroup.name shouldn't be null, empty or more than 50 chars long",
        ));
    }
    Ok(())
}

impl Group {
    /// The group that `asked` describes, called `id`, made at `now`.
    ///
    /// # Errors
    ///
    /// A 400 for what is missing, and for what cannot be.
    pub fn new(asked: Asked, id: String, now: i64) -> Result<Self, IndexError> {
        let missing = |what: &str| {
            IndexError::illegal_argument(format!("WorkloadGroup.{what} can't be null"))
        };
        let group = Self {
            id,
            name: asked.name.ok_or_else(|| missing("name"))?,
            limits: asked.limits.ok_or_else(|| missing("resourceLimits"))?,
            mode: asked.mode.ok_or_else(|| missing("resiliencyMode"))?,
            settings: Settings::new(),
            throttling: Throttling::default(),
            updated_at: now,
        };
        check_name(&group.name)?;
        if group.limits.is_empty() {
            return Err(IndexError::illegal_argument(
                "WorkloadGroup.resourceLimits should at least have 1 resource limit",
            ));
        }
        group.changed(
            Asked {
                settings: asked.settings,
                throttling: asked.throttling,
                ..Asked::default()
            },
            now,
        )
    }

    /// The group after the change that `asked` describes, at `now`. A name does not change.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for a throttling that cannot be.
    pub fn changed(&self, asked: Asked, now: i64) -> Result<Self, IndexError> {
        let mut group = self.clone();
        group.limits.extend(asked.limits.unwrap_or_default());
        group.mode = asked.mode.unwrap_or(group.mode);
        if let Some(changes) = asked.settings {
            if changes.is_empty() {
                group.settings.clear();
            }
            for (name, text) in changes {
                match text {
                    Some(text) => group.settings.insert(name, text),
                    None => group.settings.remove(&name),
                };
            }
        }
        if let Some(changes) = asked.throttling {
            if changes.is_empty() {
                group.throttling = Throttling::default();
            }
            for (key, text) in changes {
                group.throttling.set(&key, text.as_deref())?;
            }
        }
        group.throttling.check()?;
        group.updated_at = now;
        Ok(group)
    }
}

#[cfg(test)]
mod tests;
