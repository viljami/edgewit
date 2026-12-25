//! The root of a mapping: `dynamic` (spec §4), and how `dynamic: true` types a new string (ADR 0077):
//! `date_detection`, `dynamic_date_formats`, `numeric_detection` and `dynamic_templates` (ADR 0078), kept and shown
//! only when given, as in OpenSearch.
//! <https://docs.opensearch.org/3.10/mappings/#dynamic-mapping-settings>

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    FieldType, Mappings, Options, Properties, SearchedBy, Skips, Unindexed,
    templates::{self, DynamicTemplate},
};
use crate::{
    analysis::registry::Analyzers,
    date_format::{self, FormatError},
    error::IndexError,
    fields,
};

impl Default for Mappings {
    /// No fields, and OpenSearch's default `dynamic` without having been given it.
    fn default() -> Self {
        Self {
            dynamic: Dynamic::default(),
            dynamic_set: false,
            properties: Properties::new(),
            meta: None,
            options: Options::new(),
            detection: Detection::default(),
            routing_required: false,
            follows_options: true,
            unindexed: Unindexed::default(),
            analyzers: Analyzers::builtin(),
            order: Arc::default(),
            similarities: Arc::default(),
            skips: Skips::default(),
            knn: SearchedBy::default(),
            restricted: None,
        }
    }
}

/// For a user with field-level security or masks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restricted {
    /// The mappings with everything that the user may not see.
    pub all: Arc<Mappings>,
    /// Whether that is more than other names of masked fields.
    pub hides_fields: bool,
    /// The mappings that queries read, when roles mask fields: without these.
    pub searched: Option<Arc<Mappings>>,
    /// In [`Self::searched`]: the mappings with the masked fields.
    pub shown: Option<Arc<Mappings>>,
}

impl Mappings {
    /// These mappings with the fields that the user of a search may not see, and their other names.
    #[must_use]
    pub fn all_fields(&self) -> &Self {
        match &self.restricted {
            Some(restricted) => &restricted.all,
            None => self,
        }
    }

    /// These mappings without the fields that the user sees masked: what a query may read, as in OpenSearch. One that found
    /// a real value would tell it, a guess at a time.
    #[must_use]
    pub fn searched(&self) -> &Self {
        let restricted = self.restricted.as_ref();
        let searched = restricted.and_then(|restricted| restricted.searched.as_deref());
        searched.unwrap_or(self)
    }

    /// What [`Self::searched`] was made of.
    #[must_use]
    pub fn shown(&self) -> &Self {
        let restricted = self.restricted.as_ref();
        let shown = restricted.and_then(|restricted| restricted.shown.as_deref());
        shown.unwrap_or(self)
    }

    /// Whether the user of a search may not see some of the fields.
    #[must_use]
    pub fn hides_fields(&self) -> bool {
        matches!(&self.restricted, Some(restricted) if restricted.hides_fields)
    }

    /// Whether the user of a search sees every field, and none of them masked.
    #[must_use]
    pub fn shows_all_values(&self) -> bool {
        self.restricted.as_ref().is_none_or(|restricted| {
            let is_masked = restricted.searched.is_some() || restricted.shown.is_some();
            !restricted.hides_fields && !is_masked
        })
    }
}

/// OpenSearch's `dynamic_date_formats` when a mapping gives none.
const DEFAULT_DATE_FORMATS: [&str; 2] = [
    "strict_date_optional_time",
    "yyyy/MM/dd HH:mm:ss||yyyy/MM/dd||epoch_millis",
];

/// Refuses `properties`, those of the root, that name a metadata field.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception`.
pub(super) fn check(properties: &Properties) -> Result<(), IndexError> {
    let Some((name, field)) = properties
        .iter()
        .find(|(name, _)| fields::is_reserved(name))
    else {
        return Ok(());
    };
    Err(IndexError::mapper_parsing(
        if matches!(field, FieldType::Object(_)) {
            format!("Field [{name}] is defined both as an object and a field")
        } else {
            format!("Field [{name}] is defined more than once")
        },
    ))
}

/// What happens to a document field the mappings do not name (spec §4). `true` is the default, as in OpenSearch
/// (ADR 0038).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dynamic {
    /// A document with an unmapped field is rejected.
    Strict,
    /// Unmapped fields are kept in `_source` but not indexed.
    False,
    /// Unmapped fields are added to the mappings with an inferred type, then indexed (ADR 0026).
    #[default]
    True,
    /// Like `strict`, except that a field a dynamic template matches is mapped by it (ADR 0078).
    StrictAllowTemplates,
    /// Like `false`, except that a field a dynamic template matches is mapped by it (ADR 0078).
    FalseAllowTemplates,
}

impl Dynamic {
    /// The value as OpenSearch shows it: always a string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::False => "false",
            Self::True => "true",
            Self::StrictAllowTemplates => "strict_allow_templates",
            Self::FalseAllowTemplates => "false_allow_templates",
        }
    }

    /// The value `text` names.
    #[must_use]
    pub fn named(text: &str) -> Option<Self> {
        [
            Self::Strict,
            Self::False,
            Self::True,
            Self::StrictAllowTemplates,
            Self::FalseAllowTemplates,
        ]
        .into_iter()
        .find(|dynamic| dynamic.as_str() == text)
    }

    /// Whether a new field may be mapped: by any type (`true`), or by a dynamic template only.
    #[must_use]
    pub fn maps_fields(self) -> bool {
        matches!(
            self,
            Self::True | Self::StrictAllowTemplates | Self::FalseAllowTemplates
        )
    }
}

/// `dynamic` as a string or a JSON boolean: `strict`, `false`, `true`, `strict_allow_templates` or
/// `false_allow_templates`.
pub(crate) fn parse_dynamic(value: &Value) -> Result<Dynamic, IndexError> {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    Dynamic::named(&text).ok_or_else(|| {
        IndexError::mapper_parsing(format!(
            "Edgewit supports [dynamic] [strict], [false], [true], [strict_allow_templates] or \
             [false_allow_templates], got [{text}]"
        ))
    })
}

/// How `dynamic` maps a new field: the detection settings and the dynamic templates (ADR 0078), each `None` until
/// a mapping gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_templates: Option<Vec<DynamicTemplate>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_detection: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_date_formats: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numeric_detection: Option<bool>,
}

impl Detection {
    /// Whether no setting was given.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Reads `key` when it is `dynamic_templates` or one of the three detection settings (`date_formats` is
    /// OpenSearch's older name for `dynamic_date_formats`); `false` for any other key.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a value that is not a boolean or an invalid date format, its
    /// `mapper_parsing_exception` for an `epoch_` format, and Edgewit's for a format it does not read.
    pub(super) fn set(&mut self, key: &str, value: &Value) -> Result<bool, IndexError> {
        match key {
            "date_detection" => self.date_detection = Some(boolean(key, value)?),
            "numeric_detection" => self.numeric_detection = Some(boolean(key, value)?),
            "dynamic_date_formats" | "date_formats" => {
                self.dynamic_date_formats = Some(date_formats(value)?);
            }
            "dynamic_templates" => self.dynamic_templates = Some(templates::parse(value)?),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Adds the settings that were given to a rendered mapping.
    pub(super) fn render(&self, out: &mut Map<String, Value>) {
        if let Some(templates) = &self.dynamic_templates {
            let shown = templates.iter().map(DynamicTemplate::render).collect();
            out.insert("dynamic_templates".to_owned(), Value::Array(shown));
        }
        if let Some(formats) = &self.dynamic_date_formats {
            out.insert("dynamic_date_formats".to_owned(), formats.clone().into());
        }
        if let Some(dates) = self.date_detection {
            out.insert("date_detection".to_owned(), dates.into());
        }
        if let Some(numbers) = self.numeric_detection {
            out.insert("numeric_detection".to_owned(), numbers.into());
        }
    }

    /// Takes the settings `update` gives.
    pub(super) fn merge(&mut self, update: &Self) {
        if update.dynamic_templates.is_some() {
            self.dynamic_templates.clone_from(&update.dynamic_templates);
        }
        if update.date_detection.is_some() {
            self.date_detection = update.date_detection;
        }
        if update.dynamic_date_formats.is_some() {
            self.dynamic_date_formats
                .clone_from(&update.dynamic_date_formats);
        }
        if update.numeric_detection.is_some() {
            self.numeric_detection = update.numeric_detection;
        }
    }

    /// The first template that maps the new field `name` at `path` whose detected type is `kind`.
    #[must_use]
    pub fn template_for(&self, path: &str, name: &str, kind: &str) -> Option<&DynamicTemplate> {
        self.dynamic_templates
            .iter()
            .flatten()
            .find(|template| template.matches(path, name, kind))
    }

    /// Whether a string may become a `date`: `true` unless `date_detection` is `false`.
    #[must_use]
    pub fn dates(&self) -> bool {
        self.date_detection.unwrap_or(true)
    }

    /// Whether a string may become a `long` or `float`: `false` unless `numeric_detection` is `true`.
    #[must_use]
    pub fn numbers(&self) -> bool {
        self.numeric_detection.unwrap_or(false)
    }

    /// The formats a string is tried with, in order.
    #[must_use]
    pub fn date_formats(&self) -> Vec<&str> {
        self.dynamic_date_formats.as_ref().map_or_else(
            || DEFAULT_DATE_FORMATS.to_vec(),
            |formats| formats.iter().map(String::as_str).collect(),
        )
    }
}

/// A boolean as OpenSearch's `nodeBooleanValue` reads it: `true`, `false`, or those as strings.
fn boolean(key: &str, value: &Value) -> Result<bool, IndexError> {
    match value {
        Value::Bool(flag) => Ok(*flag),
        Value::String(text) if text == "true" => Ok(true),
        Value::String(text) if text == "false" => Ok(false),
        _ => Err(IndexError::illegal_argument(format!(
            "Could not convert [{key}] to boolean"
        ))),
    }
}

/// `dynamic_date_formats`: an array of formats, one format, or `none` for no date detection.
fn date_formats(value: &Value) -> Result<Vec<String>, IndexError> {
    let text = |value: &Value| {
        value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned)
    };
    let formats: Vec<String> = match value {
        Value::Array(items) => items.iter().map(text).collect(),
        other if text(other) == "none" => Vec::new(),
        other => vec![text(other)],
    };
    for format in &formats {
        if format.starts_with("epoch_") {
            return Err(IndexError::mapper_parsing(format!(
                "Epoch [{format}] is not supported as dynamic date format"
            )));
        }
        date_format::check(format).map_err(|error| match error {
            FormatError::Invalid(reason) => IndexError::illegal_argument(reason),
            FormatError::Unsupported => IndexError::mapper_parsing(format!(
                "dynamic date format [{format}] is not supported by Edgewit"
            )),
        })?;
    }
    Ok(formats)
}
