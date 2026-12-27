//! Sigma rules as OpenSearch's security analytics plugin reads them (ADR 0423): what a rule says about itself
//! ([`rule`]), the parts of its detection ([`detection`]), how its condition joins them ([`condition`]), and the
//! [`expr::Expr`] that comes of it, which a document is held against. It does not search or keep anything.
//! <https://sigmahq.io/sigma-specification/>

pub mod condition;
pub mod detection;
pub mod document;
pub mod expr;
pub mod log_type;
pub mod rule;
mod text;
mod value;

use serde_json::{Map, Value};

/// Why a rule cannot be used: each thing that is wrong, by the name of the plugin's error for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub Vec<(&'static str, String)>);

impl Refused {
    /// One thing that is wrong.
    #[must_use]
    pub fn of(kind: &'static str, reason: impl Into<String>) -> Self {
        Self(vec![(kind, reason.into())])
    }

    /// The reason as the plugin gives it: an object, as text.
    #[must_use]
    pub fn reason(&self) -> String {
        let named = self.0.iter();
        let named = named.map(|(kind, reason)| ((*kind).to_owned(), Value::from(reason.as_str())));
        Value::Object(named.collect::<Map<_, _>>()).to_string()
    }
}
