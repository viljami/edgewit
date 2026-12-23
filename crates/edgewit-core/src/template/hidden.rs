//! Templates and `index.hidden` (ADR 0110): a template that matches every index may not hide them all, and does not
//! apply to an index created hidden.

use serde_json::Value;

use super::{IndexTemplate, Templates, body};
use crate::{
    error::{ErrorKind, IndexError},
    settings::HIDDEN,
};

/// The create body of a hidden index.
pub(crate) const HIDE: &[u8] = br#"{"settings":{"index.hidden":true}}"#;

pub(super) const GLOBAL: &str =
    "global composable templates may not specify the setting index.hidden";

impl IndexTemplate {
    /// Whether the template matches every index.
    #[must_use]
    pub fn is_global(&self) -> bool {
        self.index_patterns
            .iter()
            .any(|pattern| !pattern.is_empty() && pattern.bytes().all(|byte| byte == b'*'))
    }

    /// Whether the template sets `index.hidden`.
    #[must_use]
    pub fn hides(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|settings| settings.contains_key(HIDDEN))
    }
}

/// Whether the create body `body` asks for a hidden index. A body that does not parse asks for nothing here: it is
/// refused where it is read.
#[must_use]
pub fn asked(body: &[u8]) -> bool {
    given(body) == Some(true)
}

/// The `index.hidden` of the create body `body`.
pub(super) fn given(body: &[u8]) -> Option<bool> {
    let body: Value = serde_json::from_slice(body).ok()?;
    let hidden = body::flatten(body.get("settings")?).remove(HIDDEN)?;
    Some(hidden == "true")
}

/// Refuses index template `name` when it matches every index and its component templates hide them.
///
/// # Errors
///
/// OpenSearch's `invalid_index_template_exception`, or `i_o_exception`.
pub fn check_composed(
    name: &str,
    template: &IndexTemplate,
    components: &Templates,
) -> Result<(), IndexError> {
    if template.is_global() && components.compose(template.clone())?.hides() {
        return Err(IndexError::of(
            ErrorKind::InvalidIndexTemplateException,
            format!("index_template [{name}] invalid, cause [{GLOBAL}]"),
        ));
    }
    Ok(())
}

/// Refuses component template `name` when it would hide every index through one of the `templates`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`, or `i_o_exception`.
pub fn check_component(
    name: &str,
    component: &IndexTemplate,
    templates: &Templates,
) -> Result<(), IndexError> {
    if !component.hides() {
        return Ok(());
    }
    let mut guard = templates.store.lock();
    let global: Vec<&str> = templates
        .store
        .loaded(&mut guard)?
        .iter()
        .filter(|(_, template)| {
            template.is_global() && template.composed_of.iter().any(|part| part == name)
        })
        .map(|(template, _)| template.as_str())
        .collect();
    if global.is_empty() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "cannot update component template [{name}] because the following global templates would resolve to \
         specifying the [{HIDDEN}] setting: [{}]",
        global.join(",")
    )))
}

#[cfg(test)]
mod tests;
