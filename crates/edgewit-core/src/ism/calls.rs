//! What actions ask the node for beyond its engine: its own API, and messages to channels.

use std::fmt::Write;

use serde_json::Value;

use super::notification::Target;

/// An answer that is an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub status: u16,
    pub reason: String,
}

/// The node's own API.
pub trait Calls {
    /// Sends a request with the permissions of `user`, who wrote the policy, and reads its JSON answer.
    ///
    /// # Errors
    ///
    /// The answer is an error.
    fn call(
        &self,
        user: Option<&Value>,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Refused>;
}

/// The node's own API for the user of one policy.
pub(super) struct AsUser<'a> {
    pub api: &'a dyn Calls,
    pub user: Option<&'a Value>,
}

impl AsUser<'_> {
    pub fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Refused> {
        self.api.call(self.user, method, path, body)
    }
}

/// `name` as a part of a path.
pub(super) fn segment(name: &str) -> String {
    name.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b"-_.~:".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

/// The channels messages go to.
pub trait Channels {
    /// Sends a message, and waits until it has arrived.
    ///
    /// # Errors
    ///
    /// Why it has not.
    fn notify(&self, to: &Target, title: &str, text: &str) -> Result<(), String>;
}

#[cfg(test)]
pub(super) mod tests;
