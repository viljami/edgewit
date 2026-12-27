//! What an agent says when it fails. OpenSearch names its Java classes there, not the types that its other errors have.

use edgewit_ml::Refusal;
use serde_json::{Value, json};

/// Types whose class is not named like them.
const CLASSES: [(&str, &str); 7] = [
    ("m_l_exception", "MLException"),
    ("status_exception", "OpenSearchStatusException"),
    ("exception", "OpenSearchException"),
    ("i_o_exception", "IOException"),
    ("security_exception", "OpenSearchSecurityException"),
    (
        "m_l_resource_not_found_exception",
        "MLResourceNotFoundException",
    ),
    ("timeout_exception", "OpenSearchTimeoutException"),
];

/// Why an agent failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub status: u16,
    /// The type of the error, such as `illegal_argument_exception`.
    pub kind: String,
    pub reason: String,
}

impl From<Refusal> for Fault {
    fn from(refusal: Refusal) -> Self {
        Self {
            status: refusal.status,
            kind: refusal.kind.to_owned(),
            reason: refusal.reason,
        }
    }
}

impl Fault {
    /// The body of the answer.
    #[must_use]
    pub fn body(&self) -> Value {
        let who = if self.status == 400 {
            "Invalid Request"
        } else {
            "System Error"
        };
        json!({"status": self.status, "error": {
            "type": class(&self.kind), "reason": who, "details": self.reason,
        }})
    }
}

/// The class of the error type `kind`.
fn class(kind: &str) -> String {
    if let Some((_, class)) = CLASSES.iter().find(|(known, _)| *known == kind) {
        return (*class).to_owned();
    }
    let words = kind.split('_').map(|word| {
        let (first, rest) = word.split_at(usize::from(!word.is_empty()));
        first.to_uppercase() + rest
    });
    words.collect()
}

#[cfg(test)]
mod tests;
