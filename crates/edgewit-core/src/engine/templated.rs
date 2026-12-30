//! What templates give a new index.

use std::sync::Arc;

use serde_json::Value;

use super::Engine;
use crate::{
    error::IndexError,
    scripts::{Scripts, Shelf},
    search_pipeline::store::Pipelines,
    template::{
        self, IndexTemplate,
        legacy::LegacyTemplates,
        simulate::{self, Asked},
    },
};

impl Engine {
    /// The legacy index templates (ADR 0200).
    #[must_use]
    pub const fn legacy_templates(&self) -> &LegacyTemplates {
        &self.legacy_templates
    }

    /// The stored scripts (ADR 0220).
    #[must_use]
    pub const fn scripts(&self) -> &Arc<Scripts> {
        &self.scripts
    }

    /// The stored scripts for an index's searches.
    #[must_use]
    pub fn shelf(&self) -> Shelf {
        Shelf(Some(Arc::clone(&self.scripts)))
    }

    /// The stored search pipelines (ADR 0228).
    #[must_use]
    pub const fn search_pipelines(&self) -> &Pipelines {
        &self.search_pipelines
    }

    /// What `asked` shows of the templates ([`simulate::simulate`]).
    ///
    /// # Errors
    ///
    /// As [`simulate::simulate`].
    pub fn simulate_template(&self, asked: Asked) -> Result<Option<Value>, IndexError> {
        let stored = (&self.templates, &self.components, &self.legacy_templates);
        simulate::simulate(asked, stored.0, stored.1, stored.2)
    }

    /// The create body of a new index `name`: `body` over the composable template that matches, or else over the legacy ones.
    pub(super) fn templated(&self, name: &str, body: &[u8]) -> Result<Vec<u8>, IndexError> {
        let hidden = template::hidden::asked(body);
        match self.templates.matching(name, hidden)? {
            Some((
                template,
                IndexTemplate {
                    data_stream: Some(_),
                    ..
                },
            )) => Err(IndexError::illegal_argument(format!(
                "cannot create index with name [{name}], because it matches with template [{template}] that creates \
                 data streams only, use create data stream api instead"
            ))),
            Some((_, template)) => {
                let mut composed = self.components.compose(template)?;
                composed.name_aliases(name);
                Ok(template::merge(&composed, body))
            }
            None => self.legacy_templates.apply(name, body),
        }
    }
}
