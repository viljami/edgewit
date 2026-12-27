//! `POST _plugins/_ism/explain[/{index}]`: which of the managed indices the answer keeps.
//! <https://docs.opensearch.org/3.10/im-plugin/ism/api/#explain-index>

use serde_json::Value;

use super::change::{fields, tree};
use crate::{
    error::IndexError,
    search::{given, params::text},
};

/// What a managed index has to have.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Filter {
    policy_id: Option<String>,
    state: Option<String>,
    action_type: Option<String>,
    failed: Option<bool>,
}

impl Filter {
    /// Parses the body of a request. As in OpenSearch, unknown fields are passed over.
    ///
    /// # Errors
    ///
    /// `parse_exception` for an empty body, `json_parse_exception` for one that is no JSON, `parsing_exception` for a
    /// body or a `filter` that is no object, and an error for a value of another type.
    pub fn parse(body: &[u8]) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::parse("request body is required"));
        }
        let mut filter = Self::default();
        let body = tree(body)?;
        for given in fields(&body)?.iter().filter(|given| given.name == "filter") {
            for field in fields(&given.value)? {
                let value = &field.value;
                match field.name.as_str() {
                    "policy_id" => filter.policy_id = Some(text(value)?),
                    "state" => filter.state = Some(text(value)?),
                    "action_type" => filter.action_type = Some(text(value)?),
                    "failed" => filter.failed = Some(given::flag(value)?),
                    _ => {}
                }
            }
        }
        Ok(filter)
    }

    /// Whether an index under the policy `id` is looked at. Another counts as one that no policy manages.
    pub(super) fn asks_for(&self, id: &str) -> bool {
        self.policy_id.as_deref().is_none_or(|wanted| wanted == id)
    }

    /// Whether the entry `shown` of an index stays. One whose policy has not started yet does.
    pub(super) fn keeps(&self, shown: &Value) -> bool {
        let is = |wanted: &Option<String>, of: &str| {
            wanted.is_none() || shown[of]["name"].as_str() == wanted.as_deref()
        };
        let failed = |of: &str| shown[of]["failed"].as_bool() == self.failed;
        shown["policy_seq_no"].is_null()
            || is(&self.state, "state")
                && is(&self.action_type, "action")
                && (self.failed.is_none() || failed("action") || failed("retry_info"))
    }
}

#[cfg(test)]
mod tests;
