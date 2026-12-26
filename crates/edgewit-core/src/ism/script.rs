//! The mustache templates that actions hold, with parameters of their own.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    error::IndexError,
    mustache::{Escape, Limits, Template},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Script {
    pub source: String,
    /// What the template knows besides `ctx`.
    pub params: Option<Map<String, Value>>,
}

impl Script {
    pub(super) fn render(&self) -> Value {
        let mut shown = json!({"source": self.source, "lang": "mustache"});
        if let Some(params) = &self.params {
            shown["params"] = json!(params);
        }
        shown
    }

    /// The text for the index that `ctx` tells of.
    pub(super) fn text(&self, ctx: Value) -> Result<String, IndexError> {
        let mut model = self.params.clone().unwrap_or_default();
        model.insert("ctx".to_owned(), ctx);
        let template = Template::parse(&self.source, Escape::Json)?;
        template.render(&Value::Object(model), Limits::SEARCH)
    }
}
