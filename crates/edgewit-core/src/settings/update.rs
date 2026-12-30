//! `PUT /{index}/_settings`: the settings of an index that change after it is created.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-settings/>

use serde_json::Value;

use super::{
    IndexSettings, PARTITION_SIZE, REPLICATION_TYPE, SHARDS, TIMESTAMP_FIELD, analysis,
    cluster_wide, flat, ingestion, joined, lenient, queries, sorted, storage, without_effect,
};
use crate::{
    analysis::definitions, catalog::IndexMeta, error::IndexError, mapping::Mappings, render,
    similarity,
};

/// A `PUT /{index}/_settings` body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    /// `index.`-prefixed keys and their values as text, `None` to reset one to its default.
    settings: Vec<(String, Option<String>)>,
    /// Those under `index.analysis.` as they were given.
    analysis: Vec<(String, Value)>,
}

impl Update {
    /// The change of the setting `key` to `value`.
    pub(super) fn one(key: String, value: &str) -> Self {
        Self {
            settings: vec![(key, Some(value.to_owned()))],
            analysis: Vec::new(),
        }
    }

    /// The settings this update sets, by their `index.` key; `None` to reset one.
    #[must_use]
    pub fn entries(&self) -> &[(String, Option<String>)] {
        &self.settings
    }

    /// What is left of the change where the settings that `index` has already stay as they are.
    #[must_use]
    pub fn beside(&self, index: &IndexMeta) -> Self {
        let known = flat(&render::index(index)["settings"]);
        // It does not show its secrets.
        let is_new = |key: &str| {
            known.iter().all(|(has, _)| has != key) && !index.settings.ingestion.has(key)
        };
        let new = self.settings.iter().filter(|(key, _)| is_new(key));
        let analysis = self.analysis.iter().filter(|(key, _)| is_new(key));
        Self {
            settings: new.cloned().collect(),
            analysis: analysis.cloned().collect(),
        }
    }

    /// Parses a `PUT /{index}/_settings` body: settings in plain, nested or `index.`-prefixed form, optionally
    /// wrapped in `settings`, as OpenSearch reads them.
    ///
    /// # Errors
    ///
    /// `parse_exception` for an empty body or invalid JSON, `action_request_validation_exception` when there is no
    /// setting, `settings_exception` for an unknown one, and the value errors of [`IndexSettings::parse`] for the
    /// settings that may change.
    pub fn from_body(body: &[u8]) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::parse("request body is required"));
        }
        let value: Value = serde_json::from_slice(body)
            .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?;
        let value = value.get("settings").unwrap_or(&value);
        let changes = if value.is_object() {
            flat(value)
        } else {
            Vec::new()
        };
        if changes.is_empty() {
            return Err(IndexError::validation("no settings to update"));
        }
        let mut scratch = IndexSettings::default();
        for (key, value) in &changes {
            if [SHARDS, TIMESTAMP_FIELD].contains(&key.as_str()) {
                continue;
            }
            scratch.set(key, value.as_deref())?;
        }
        cluster_wide::get().check_refresh(&changes)?;
        Ok(Self {
            settings: changes,
            analysis: analysis(value),
        })
    }
}

impl IndexSettings {
    /// Applies a `PUT /{index}/_settings` change to the settings of index `name` (uuid `uuid`) with `mappings`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a setting fixed at creation (`number_of_shards`, and
    /// `timestamp_field`, ADR 0012), those of [`IndexSettings::parse`] and of [`IndexSettings::check_mappings`].
    /// The `index.analysis` settings and what an index ignores change only while the index is `closed`.
    pub fn update(
        &mut self,
        update: &Update,
        name: &str,
        uuid: &str,
        mappings: &Mappings,
        closed: bool,
    ) -> Result<(), IndexError> {
        let fixed: Vec<&str> = update
            .settings
            .iter()
            .map(|(key, _)| key.as_str())
            .filter(|key| {
                [SHARDS, TIMESTAMP_FIELD, REPLICATION_TYPE, PARTITION_SIZE].contains(key)
                    || without_effect::is_fixed(key)
                    || (!closed
                        && (lenient::has(key)
                            || storage::is_static(key)
                            || ingestion::is_static(key)
                            || queries::is_static(key)
                            || key.starts_with(definitions::PREFIX)
                            || key.starts_with(similarity::PREFIX)
                            || key.starts_with(sorted::PREFIX)))
            })
            .collect();
        if !fixed.is_empty() {
            return Err(IndexError::illegal_argument(format!(
                "Can't update non dynamic settings [[{}]] for open indices [[{name}/{uuid}]]",
                fixed.join(", ")
            )));
        }
        let is_final = |(key, _): &&(String, _)| {
            key.starts_with(sorted::PREFIX) || storage::is_final(key) || ingestion::is_final(key)
        };
        if let Some((key, _)) = update.settings.iter().find(is_final) {
            let reason = format!("final {name} setting [{key}], not updateable");
            return Err(IndexError::settings(reason));
        }
        cluster_wide::copies::check_changes(name, &update.settings)?;
        if let Some(refused) = joined(self.set_all(&update.settings)) {
            return Err(refused);
        }
        for (key, value) in &update.analysis {
            self.analysis.set(key, value);
        }
        self.expand_replicas();
        self.check_search_replicas()?;
        self.check_active_copies()?;
        self.check_mappings(mappings)
    }
}
