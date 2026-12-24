//! What templates give a new index.

use super::Engine;
use crate::{
    error::IndexError,
    scripts::Scripts,
    search_pipeline::store::Pipelines,
    template::{self, IndexTemplate, legacy::LegacyTemplates},
};

impl Engine {
    /// The legacy index templates (ADR 0200).
    #[must_use]
    pub const fn legacy_templates(&self) -> &LegacyTemplates {
        &self.legacy_templates
    }

    /// The stored scripts (ADR 0220).
    #[must_use]
    pub const fn scripts(&self) -> &Scripts {
        &self.scripts
    }

    /// The stored search pipelines (ADR 0228).
    #[must_use]
    pub const fn search_pipelines(&self) -> &Pipelines {
        &self.search_pipelines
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
            Some((_, template)) => Ok(template::merge(&self.components.compose(template)?, body)),
            None => self.legacy_templates.apply(name, body),
        }
    }
}
