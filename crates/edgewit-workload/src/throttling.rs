//! `throttling` of a group: how many of its searches may run at once, on each node and in the whole cluster.

use edgewit_core::{error::IndexError, setting};
use serde::{Deserialize, Serialize};

/// Who shares the limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Username,
    Role,
}

impl By {
    const fn name(self) -> &'static str {
        match self {
            Self::Username => "username",
            Self::Role => "role",
        }
    }
}

/// The limits of a group; one without any does not throttle.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Throttling {
    /// The whole group shares the limits without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_limit: Option<u32>,
}

const NODE: &str = "node_limit";
const SHARED: &str = "shared_limit";

/// The value of the limit `key`.
fn limit(key: &str, text: &str) -> Result<u32, IndexError> {
    let number = setting::whole(key, text, i32::MIN, i32::MAX)?;
    u32::try_from(number).map_err(|_| {
        IndexError::illegal_argument(format!(
            "throttling.{key} must be non-negative but was {number}"
        ))
    })
}

fn by(text: &str) -> Result<By, IndexError> {
    let known = [By::Username, By::Role];
    let found = known.into_iter().find(|by| by.name() == text);
    found.ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "throttling.by must be one of [username, role] when set but was '{text}'"
        ))
    })
}

impl Throttling {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Sets `key` to what `text` says, or to nothing.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for an unknown key and for a value that it does not take.
    pub fn set(&mut self, key: &str, text: Option<&str>) -> Result<(), IndexError> {
        let set = match key {
            "by" => text.map(by).transpose().map(|by| self.by = by),
            NODE => {
                let limit = text.map(|text| limit(key, text)).transpose();
                limit.map(|limit| self.node_limit = limit)
            }
            SHARED => {
                let limit = text.map(|text| limit(key, text)).transpose();
                limit.map(|limit| self.shared_limit = limit)
            }
            _ => {
                let reason = format!("Unknown throttle setting: {key}");
                return Err(IndexError::illegal_argument(reason));
            }
        };
        set.map_err(|refused| {
            let (text, why) = (text.unwrap_or_default(), &refused.reason);
            let reason = format!("Invalid value '{text}' for throttling.{key}: {why}");
            IndexError::illegal_argument(reason).with_caused_by(refused)
        })
    }

    /// Refuses limits that let no search through, and none where `by` needs one.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400.
    pub fn check(&self) -> Result<(), IndexError> {
        let refused = |reason: String| Err(IndexError::illegal_argument(reason));
        let shown =
            |limit: Option<u32>| limit.map_or("unset".to_owned(), |limit| limit.to_string());
        match (self.node_limit, self.shared_limit) {
            (None, None) if self.by.is_some() => refused(
                "throttling.node_limit or throttling.shared_limit is required when throttling.by is set; set \
                 throttling as null to disable throttling instead"
                    .to_owned(),
            ),
            (node, shared) if node.max(shared) == Some(0) => refused(format!(
                "Effective throttle ceiling is 0 (node_limit={}, shared_limit={}); this would reject all requests. \
                 Set at least one limit to a positive value, or set throttling as null to disable throttling",
                shown(node),
                shown(shared)
            )),
            _ => Ok(()),
        }
    }

    /// Who shares the limits with a search of `user`, who has `roles`: `None` when it is not throttled, because it has
    /// nobody that they are for. Of several roles it is the first in the order of the alphabet.
    #[must_use]
    pub fn sharer(&self, user: Option<&str>, roles: &[String]) -> Option<Sharer> {
        if self.node_limit.max(self.shared_limit).unwrap_or(0) == 0 {
            return None;
        }
        let name = match self.by {
            None => return Some(Sharer::default()),
            Some(By::Username) => user.map(str::to_owned),
            Some(By::Role) => roles.iter().min().cloned(),
        };
        let of = Some((self.by?, name.filter(|name| !name.is_empty())?));
        Some(Sharer { of })
    }
}

/// Those who share a limit: everyone in the group, a user, or those with a role.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sharer {
    of: Option<(By, String)>,
}

impl Sharer {
    /// What their searches are counted under in the group `id`.
    #[must_use]
    pub fn key(&self, id: &str) -> String {
        match &self.of {
            None => format!("{id}:group:group"),
            Some((by, name)) => format!("{id}:{}:{name}", by.name()),
        }
    }

    /// OpenSearch's words for them in the group `name`.
    #[must_use]
    pub fn described(&self, name: &str) -> String {
        match &self.of {
            None => format!("workload group [{name}]"),
            Some((by, who)) => format!("workload group [{name}] for {} [{who}]", by.name()),
        }
    }
}

/// Which limits a search found taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breach {
    /// All that there are.
    Full,
    /// The node that counts for the whole cluster did not answer.
    Uncounted,
}

impl Throttling {
    /// OpenSearch's words for a search that `breach` keeps from running, of those whom `who` describes.
    #[must_use]
    pub fn refusal(&self, who: &str, breach: Breach) -> String {
        let node = self.node_limit.filter(|limit| *limit > 0);
        let shared = self.shared_limit.unwrap_or(0);
        let uncounted = format!(
            "could not check its shared limit of {shared} concurrent requests (cluster-wide throttle unavailable)"
        );
        let why = match (breach, node, shared) {
            (Breach::Uncounted, Some(node), _) => {
                format!("reached its per-node limit of {node} concurrent requests and {uncounted}")
            }
            (Breach::Uncounted, None, _) => uncounted,
            (Breach::Full, Some(node), 0) => {
                format!("reached its per-node limit of {node} concurrent requests")
            }
            (Breach::Full, Some(node), shared) => format!(
                "reached its per-node limit of {node} and shared limit of {shared} concurrent requests"
            ),
            (Breach::Full, None, shared) => {
                format!("reached its shared limit of {shared} concurrent requests")
            }
        };
        format!("Request throttled: {who} {why}.")
    }
}

#[cfg(test)]
mod tests;
