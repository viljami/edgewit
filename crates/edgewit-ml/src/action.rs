//! What a connector can do: a request to a model server, with placeholders for what each call brings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Refusal,
    fields::{object, text, texts, unsupported},
    post, pre,
};

/// The most characters a name has.
const MAX_NAME: usize = 64;

/// The types of actions, by the names that OpenSearch shows. Edgewit runs `PREDICT`.
const TYPES: [&str; 5] = [
    "PREDICT",
    "EXECUTE",
    "BATCH_PREDICT",
    "CANCEL_BATCH_PREDICT",
    "BATCH_PREDICT_STATUS",
];

/// The type of the action that `_predict` runs.
pub const PREDICT: &str = TYPES[0];

/// The type of the actions that tools run.
pub const EXECUTE: &str = TYPES[1];

/// Headers that say who sent a request or where it goes, which a call may not fill in.
const FIXED_HEADERS: [&str; 16] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "x-api-key",
    "x-auth-token",
    "x-auth-header",
    "x-forwarded-for",
    "x-real-ip",
    "x-client-ip",
    "cf-connecting-ip",
    "true-client-ip",
    "x-originating-ip",
    "host",
    "x-forwarded-host",
    "x-forwarded-server",
    "forwarded",
];

/// One action of a connector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub action_type: String,
    pub method: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_process_function: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_process_function: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Action {
    /// The action that `value` describes.
    ///
    /// # Errors
    ///
    /// It has no type, URL or method, or one that cannot be used.
    pub fn read(value: &Value) -> Result<Self, Refusal> {
        let fields = object(value, "actions")?;
        unsupported(fields, &["supports_structured_output"])?;
        let action_type = text(fields, "action_type")?.map(|name| name.to_uppercase());
        if let Some(unknown) = action_type.as_deref().filter(|name| !TYPES.contains(name)) {
            return Err(Refusal::bad(format!(
                "No enum constant org.opensearch.ml.common.connector.ConnectorAction.ActionType.{unknown}"
            )));
        }
        let needed = |value: Option<String>, what: &str| {
            value.ok_or_else(|| Refusal::bad(format!("{what} can't be null")))
        };
        let action = Self {
            action_type: needed(action_type, "action type")?,
            url: needed(text(fields, "url")?, "url")?,
            method: needed(text(fields, "method")?, "method")?,
            headers: texts(fields, "headers")?,
            request_body: text(fields, "request_body")?,
            pre_process_function: text(fields, "pre_process_function")?,
            post_process_function: text(fields, "post_process_function")?,
            name: text(fields, "name")?,
        };
        action.check()?;
        Ok(action)
    }

    fn check(&self) -> Result<(), Refusal> {
        if let Some(name) = &self.name {
            check_name(name)?;
        }
        for (what, function, is_known) in [
            (
                "pre_process_function",
                &self.pre_process_function,
                pre::is_known as fn(&str) -> bool,
            ),
            (
                "post_process_function",
                &self.post_process_function,
                post::is_known,
            ),
        ] {
            if function.as_deref().is_some_and(|name| !is_known(name)) {
                return Err(Refusal::bad(format!(
                    "[{what}] is not one of the built-in functions, such as [connector.{}.default.embedding]: \
                     Edgewit runs no Painless scripts",
                    what.trim_end_matches("_function")
                )));
            }
        }
        let headers = self.headers.iter().flatten();
        for (name, value) in headers {
            if FIXED_HEADERS.contains(&name.to_lowercase().as_str())
                && value.contains("${parameters.")
            {
                return Err(Refusal::bad(format!(
                    "Header '{name}' cannot use ${{parameters.*}} placeholders for security reasons. Use \
                     ${{credential.*}} instead."
                )));
            }
        }
        Ok(())
    }
}

fn check_name(name: &str) -> Result<(), Refusal> {
    if name.chars().any(|c| c < ' ') {
        return Err(Refusal::bad(
            "Action name must not contain control characters",
        ));
    }
    if name.chars().count() > MAX_NAME {
        return Err(Refusal::bad(format!(
            "Action name exceeds maximum length of {MAX_NAME} characters"
        )));
    }
    let is_good = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    if name.is_empty() || !name.chars().all(is_good) {
        return Err(Refusal::bad(
            "Action name contains invalid characters. Only alphanumeric characters, hyphens, and underscores are \
             allowed",
        ));
    }
    if TYPES.contains(&name.to_uppercase().as_str()) {
        return Err(Refusal::bad(format!(
            "name can't be one of action type [{}]",
            TYPES.join(", ")
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
