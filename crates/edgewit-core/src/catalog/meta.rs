//! What the catalog holds about one index.

use std::{
    collections::BTreeMap,
    io,
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::{
    alias::Alias,
    analysis::{differences::Differences, registry::Analyzers},
    data_stream::Backing,
    error::IndexError,
    ingestion::Resumed,
    mapping::Mappings,
    settings::{IndexSettings, Update},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct IndexMeta {
    pub name: String,
    pub uuid: String,
    /// Epoch milliseconds.
    pub creation_date: u64,
    /// Catalogs written before T-52 have none: they get OpenSearch's defaults, as every index had then.
    #[serde(default)]
    pub settings: IndexSettings,
    /// Catalogs written before T-53 have none: they get the default, `dynamic: strict` without fields.
    #[serde(default)]
    pub mappings: Mappings,
    /// The aliases that point to this index (T-147). Catalogs written before have none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, Alias>,
    /// Closed with `POST /{index}/_close`: its data stays, but it can be neither read nor written until opened.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    /// Told by `POST /{index}/ingestion/_pause` not to read its stream (ADR 0490).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ingestion_paused: bool,
    /// What `POST /{index}/ingestion/_resume` told its readers (ADR 0491).
    #[serde(default, skip_serializing_if = "Resumed::is_never")]
    pub ingestion_resumed: Resumed,
    /// The data stream this is a backing index of (ADR 0130).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_stream: Option<Backing>,
    /// For a search by a user with field-level security: the fields shown ([`crate::restrict`]). Never stored.
    #[serde(skip)]
    pub shown_fields: Option<std::sync::Arc<crate::restrict::FieldRule>>,
    /// For a search by a user with field masking: the fields masked ([`crate::restrict::mask`]). Never stored.
    #[serde(skip)]
    pub masked_fields: Option<crate::restrict::Masked>,
    /// For a search by a user with document-level security: the documents shown. Never stored.
    #[serde(skip)]
    pub shown_documents: Option<crate::restrict::Shown>,
    /// For a search: the stored scripts that it may name. Never stored.
    #[serde(skip)]
    pub scripts: crate::scripts::Shelf,
}

impl Serialize for IndexMeta {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Self::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for IndexMeta {
    /// Reads the index as it is stored, and builds the analyzers that its settings define for its mappings.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut meta = Self::deserialize(deserializer)?;
        meta.mappings.skips = meta.settings.lenient.skips();
        meta.mappings.knn = meta.settings.knn();
        let defined = meta.define().and_then(|()| meta.rebuild_analyzers());
        defined.map_err(|error| {
            de::Error::custom(format!("index [{}]: {}", meta.name, error.reason))
        })?;
        Ok(meta)
    }
}

impl IndexMeta {
    /// Gives the mappings what the settings define for them, but for analyzers.
    fn define(&mut self) -> Result<(), IndexError> {
        self.mappings.order = self.settings.order()?;
        self.mappings.similarities = self.settings.similarities()?;
        self.mappings.unmapped.is_text = self.settings.maps_unmapped();
        Ok(())
    }

    /// Applies a `PUT /{index}/_settings` change.
    ///
    /// # Errors
    ///
    /// Those of [`IndexSettings::update`], of [`IndexSettings::analyzers`] and of [`Mappings::bind`].
    pub fn update_settings(&mut self, update: &Update) -> Result<(), IndexError> {
        self.settings
            .update(update, &self.name, &self.uuid, &self.mappings, self.closed)?;
        self.mappings.skips = self.settings.lenient.skips();
        self.mappings.knn = self.settings.knn();
        self.define()?;
        if self.closed {
            self.settings.check_ingestion()?;
            self.mappings.bind(&self.settings.analyzers()?)
        } else {
            // As they are: their files are read again when the index is opened.
            let differences = self.settings.limits.differences();
            let analyzers = self.mappings.analyzers.with_differences(differences);
            self.mappings.bind(&analyzers)
        }
    }

    /// Opens the index, if it is closed, whose analyzers read their files again.
    ///
    /// # Errors
    ///
    /// Those of [`Mappings::bind`].
    pub fn open(&mut self) -> Result<(), IndexError> {
        if std::mem::take(&mut self.closed) {
            self.rebuild_analyzers()?;
        }
        Ok(())
    }

    /// Builds the analyzers from the settings again, whose limits may be lower now than when the analyzers were defined.
    pub(super) fn rebuild_analyzers(&mut self) -> Result<(), IndexError> {
        // An index with rules in a file has never had more of them than a new one may have, and the file can change.
        self.rebuild(if self.settings.analysis.has_synonyms_file() {
            Differences::NEW_SYNONYMS
        } else {
            Differences::ANY
        })
    }

    /// Has the updateable analyzers read their files again.
    ///
    /// # Errors
    ///
    /// Those of [`Analyzers::refreshed`].
    pub(super) fn refresh_analyzers(&mut self) -> Result<(), IndexError> {
        if self.mappings.analyzers.updateable().next().is_none() {
            return Ok(());
        }
        let refreshed = self.mappings.analyzers.refreshed(&self.settings.analysis)?;
        self.mappings.bind(&refreshed)
    }

    /// [`Self::rebuild_analyzers`], with the rules of synonyms sets that may be new.
    pub(super) fn read_synonyms(&mut self) -> Result<(), IndexError> {
        self.rebuild(Differences::NEW_SYNONYMS)
    }

    fn rebuild(&mut self, stored: Differences) -> Result<(), IndexError> {
        let limits = &self.settings.limits;
        self.mappings.bind(&Analyzers::rebuild(
            &self.settings.analysis,
            limits.differences(),
            stored,
        )?)
    }

    /// A new index named `name`, created now, with a fresh uuid: 16 random bytes as URL-safe base64 without
    /// padding, like OpenSearch's (ADR 0005).
    ///
    /// # Errors
    ///
    /// When the system has no randomness or its clock is before 1970.
    pub fn new(name: &str) -> io::Result<Self> {
        let mut bytes = [0_u8; 16];
        getrandom::fill(&mut bytes).map_err(io::Error::other)?;
        let creation_date = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_millis();
        Ok(Self {
            name: name.to_owned(),
            uuid: URL_SAFE_NO_PAD.encode(bytes),
            creation_date: u64::try_from(creation_date).map_err(io::Error::other)?,
            settings: IndexSettings::default(),
            mappings: Mappings::default(),
            aliases: BTreeMap::new(),
            closed: false,
            ingestion_paused: false,
            ingestion_resumed: Resumed::default(),
            data_stream: None,
            shown_fields: None,
            masked_fields: None,
            shown_documents: None,
            scripts: crate::scripts::Shelf::default(),
        })
    }
}
