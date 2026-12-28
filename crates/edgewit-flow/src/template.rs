//! Templates: a workflow with a name.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    workflow::{Workflow, entries, fields, text},
};

/// The workflow that sets things up, the only one that is carried out.
pub const PROVISION: &str = "provision";

/// What can be changed without the rest.
const ALONE: [&str; 5] = ["name", "description", "use_case", "version", "ui_metadata"];

/// The version of the template, and those of OpenSearch that it is for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    compatibility: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Template {
    pub name: String,
    pub description: String,
    pub use_case: String,
    pub version: Version,
    pub workflows: BTreeMap<String, Workflow>,
    pub ui_metadata: Option<Map<String, Value>>,
    /// Milliseconds since 1970, as the two that follow.
    pub created_time: i64,
    pub last_updated_time: i64,
    pub last_provisioned_time: Option<i64>,
}

/// A version such as `2.12.0` or `3.0.0-rc1`.
fn number(value: &Value) -> Result<String, Refusal> {
    let text = text(value)?;
    let (numbers, _) = text.split_once('-').unwrap_or((&text, ""));
    let parts: Vec<_> = numbers.split('.').collect();
    let is_one =
        matches!(parts.len(), 3 | 4) && parts.iter().all(|part| part.parse::<u32>().is_ok());
    is_one.then_some(text).ok_or_else(Refusal::content)
}

impl Version {
    fn parse(value: &Value) -> Result<Self, Refusal> {
        let mut version = Self::default();
        for (name, value) in fields(value)? {
            match name.as_str() {
                "template" => version.template = Some(number(value)?),
                "compatibility" => {
                    let numbers = entries(value)?.iter().map(number);
                    version.compatibility = numbers.collect::<Result<_, _>>()?;
                }
                _ => {
                    return Err(Refusal::bad(
                        "Unable to parse field [version] in a version object.",
                    ));
                }
            }
        }
        Ok(version)
    }
}

impl Template {
    /// The template in `body`. What the API adds to templates that it shows is passed over, so that one can be sent back.
    ///
    /// # Errors
    ///
    /// It has no name, or something in it cannot be read.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let fields = fields(body)?;
        let template = Self::default().with(fields)?;
        if !fields.contains_key("name") {
            return Err(Refusal::bad("A template object requires a name."));
        }
        Ok(template)
    }

    /// The template with the changes in `body`, which are none of its workflows.
    ///
    /// # Errors
    ///
    /// It names something that cannot be changed alone, or that cannot be read.
    pub fn changed(&self, body: &Value) -> Result<Self, Refusal> {
        let fields = fields(body)?;
        if let Some(name) = fields.keys().find(|name| !ALONE.contains(&name.as_str())) {
            return Err(Refusal::bad(format!(
                "You can not update the field [{name}] without updating the whole template."
            )));
        }
        let given = fields.iter().filter(|(_, value)| !is_blank(value));
        let given = given.map(|(name, value)| (name.clone(), value.clone()));
        self.clone().with(&given.collect())
    }

    fn with(mut self, fields: &Map<String, Value>) -> Result<Self, Refusal> {
        for (name, value) in fields {
            match name.as_str() {
                "name" => text(value)?.trim().clone_into(&mut self.name),
                "description" => text(value)?.trim().clone_into(&mut self.description),
                "use_case" => text(value)?.trim().clone_into(&mut self.use_case),
                "version" => {
                    let version = Version::parse(value)?;
                    self.version.template = version.template.or(self.version.template);
                    if !version.compatibility.is_empty() {
                        self.version.compatibility = version.compatibility;
                    }
                }
                "workflows" => {
                    for (name, value) in crate::workflow::fields(value)? {
                        self.workflows.insert(name.clone(), Workflow::parse(value)?);
                    }
                }
                "ui_metadata" => {
                    self.ui_metadata = Some(crate::workflow::fields(value)?.clone());
                }
                "user"
                | "created_time"
                | "last_updated_time"
                | "last_provisioned_time"
                | "tenant_id"
                | "all_shared_principals" => {}
                _ => {
                    let reason = format!("Unable to parse field [{name}] in a template object.");
                    return Err(Refusal::bad(reason));
                }
            }
        }
        Ok(self)
    }

    /// The template as the API shows it, without credentials.
    #[must_use]
    pub fn show(&self) -> Value {
        let workflows = self.workflows.iter();
        let workflows: Map<String, Value> = workflows
            .map(|(name, workflow)| (name.clone(), workflow.show()))
            .collect();
        let mut shown = json!({
            "name": self.name,
            "description": self.description,
            "use_case": self.use_case,
            "workflows": workflows,
            "created_time": self.created_time,
            "last_updated_time": self.last_updated_time,
        });
        if self.version != Version::default() {
            shown["version"] = json!(self.version);
        }
        if let Some(metadata) = self.ui_metadata.as_ref().filter(|kept| !kept.is_empty()) {
            shown["ui_metadata"] = json!(metadata);
        }
        if let Some(time) = self.last_provisioned_time {
            shown["last_provisioned_time"] = time.into();
        }
        shown
    }
}

/// Whether `value` is a text without letters, which changes nothing.
fn is_blank(value: &Value) -> bool {
    value.as_str().is_some_and(|text| text.trim().is_empty())
}

#[cfg(test)]
mod tests;
