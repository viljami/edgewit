//! Reading the `settings` of a create body.

use serde_json::Value;

use super::{
    IndexSettings, SHARDS,
    given::{Given, analysis, flat, joined},
    private, remote_store, searchable, without_effect,
};
use crate::error::{ErrorKind, IndexError, numbered};

impl IndexSettings {
    /// Parses the create body's `settings` value, in plain, nested or `index.`-prefixed form. `null` is the default.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for what it refuses (`settings_exception`, `illegal_argument_exception`), and
    /// `illegal_argument_exception` for what spec §4 refuses beyond OpenSearch.
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        let read = Self::read(value)?;
        if let Some(refused) = joined(read.wrong) {
            return Err(refused);
        }
        if read.private.is_empty() {
            Ok(read.settings)
        } else {
            let faults: Vec<String> = read
                .private
                .iter()
                .map(|key| private::refusal(key))
                .collect();
            let why = numbered(&faults);
            Err(IndexError::of(ErrorKind::ValidationException, why))
        }
    }

    /// [`IndexSettings::parse`], with all that is wrong instead of an error.
    pub(crate) fn read(value: &Value) -> Result<Given, IndexError> {
        let mut settings = Self::default();
        let (snapshot, given): (Vec<_>, Vec<_>) = flat(value)
            .into_iter()
            .partition(|(key, value)| searchable::is_known(key, value.as_deref()));
        settings.searchable = searchable::parse(&snapshot)?;
        let (mut private, own): (Vec<_>, Vec<_>) = given
            .into_iter()
            .partition(|(key, _)| remote_store::is_known(key) || private::is_known(key));
        let mut wrong = settings.set_all(&own);
        private.retain(|(key, value)| {
            let refused = remote_store::check_at_creation(key, value.as_deref(), &settings);
            refused.unwrap_or_else(|error| {
                wrong.push((key.clone(), error));
                false
            })
        });
        for (key, value) in analysis(value) {
            settings.analysis.set(&key, &value);
        }
        if !wrong.iter().any(|(key, _)| key == SHARDS) {
            match without_effect::routing_shards(&settings) {
                Ok(shards) => settings.routing_shards = shards,
                Err(error) => wrong.push((without_effect::ROUTING_SHARDS.to_owned(), error)),
            }
        }
        wrong.sort_by(|(a, _), (b, _)| a.cmp(b));
        settings.expand_replicas();
        Ok(Given {
            settings,
            wrong,
            private: private.into_iter().map(|(key, _)| key).collect(),
        })
    }

    /// Sets the `index.`-prefixed settings `given`, and tells which could not be set.
    pub(super) fn set_all(
        &mut self,
        given: &[(String, Option<String>)],
    ) -> Vec<(String, IndexError)> {
        let refused = given.iter().filter_map(|(key, value)| {
            let error = self.set(key, value.as_deref()).err()?;
            Some((key.clone(), error))
        });
        refused.collect()
    }
}
