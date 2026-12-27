//! The `PUT /{index}` create body (spec §4, ADR 0005): top-level keys, `settings`, `mappings` and `aliases`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use std::collections::BTreeMap;

use serde_json::Value;

use crate::{
    alias::{self, Alias},
    error::{ErrorKind, IndexError},
    mapping::Mappings,
    settings::IndexSettings,
};

/// What OpenSearch says before the reason that it cannot read the mappings of an index.
pub(crate) const MAPPING: &str = "Failed to parse mapping [_doc]: ";

/// What a create body defines. An absent key is its default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreateBody {
    pub settings: IndexSettings,
    pub mappings: Mappings,
    pub aliases: BTreeMap<String, Alias>,
}

impl CreateBody {
    /// Parses a create body for a new index: [`CreateBody::read`], within the limits of its own settings.
    ///
    /// # Errors
    ///
    /// Those of [`CreateBody::read`] and [`Mappings::check_limits`].
    pub fn parse(body: &[u8]) -> Result<Self, IndexError> {
        let parsed = Self::read(body)?;
        parsed.mappings.check_limits(&parsed.settings.limits)?;
        Ok(parsed)
    }

    /// Parses a create body whatever the size of its mappings, as for an index that may exist already. An empty body
    /// is the defaults.
    ///
    /// # Errors
    ///
    /// `parse_exception` for a body that is not a JSON object or has an unknown key, the errors of
    /// [`alias::parse_map`], `illegal_argument_exception` for retention without its timestamp field (ADR 0012), the errors of
    /// [`IndexSettings::parse`], and those of [`Mappings::parse`] wrapped as OpenSearch wraps them (`Failed to parse
    /// mapping [_doc]: ...`, the mapper's message as the root cause).
    pub fn read(body: &[u8]) -> Result<Self, IndexError> {
        let mut parsed = Self::read_parts(body)?;
        let analyzers = parsed.settings.analyzers()?;
        parsed.mappings.skips = parsed.settings.lenient.skips();
        parsed.mappings.check_copies()?;
        parsed.mappings.knn = parsed.settings.knn();
        parsed.mappings.unmapped.is_text = parsed.settings.maps_unmapped();
        parsed.mappings.order = parsed.settings.order()?;
        parsed.mappings.similarities = parsed.settings.similarities()?;
        parsed.mappings.bind(&analyzers).map_err(|err| {
            let cause = err.clone();
            match err.kind {
                ErrorKind::IllegalArgumentException => err.wrapped(MAPPING).with_caused_by(cause),
                ErrorKind::MapperException => {
                    IndexError::mapper_parsing(format!("{MAPPING}{}", err.reason))
                        .with_caused_by(cause.clone())
                        .rooted_in(cause)
                }
                // Of a context whose field is not mapped.
                ErrorKind::ParseException => err,
                _ => err.wrapped(MAPPING),
            }
        })?;
        Ok(parsed)
    }

    /// The parts of a create body, each read by itself.
    fn read_parts(body: &[u8]) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Ok(Self::default());
        }
        let Value::Object(body) = serde_json::from_slice(body)
            .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?
        else {
            return Err(IndexError::parse("request body must be a JSON object"));
        };
        let mut parsed = Self::default();
        for (key, value) in &body {
            match key.as_str() {
                "settings" | "mappings" if !value.is_object() => {
                    return Err(IndexError::parse(format!("key [{key}] must be an object")));
                }
                "settings" => parsed.settings = IndexSettings::parse(value)?,
                "mappings" if is_typed(value) => {
                    return Err(IndexError::illegal_argument(
                        "The mapping definition cannot be nested under a type",
                    ));
                }
                "mappings" => {
                    parsed.mappings = Mappings::parse(value).map_err(|err| err.wrapped(MAPPING))?;
                }
                "aliases" => parsed.aliases = alias::parse_map(value)?,
                _ => {
                    return Err(IndexError::parse(format!(
                        "unknown key [{key}] for create index"
                    )));
                }
            }
        }
        parsed.settings.check_mappings(&parsed.mappings)?;
        Ok(parsed)
    }
}

/// Whether `mappings` are those of a type, as before OpenSearch.
fn is_typed(mappings: &Value) -> bool {
    let root = mappings.as_object();
    root.is_some_and(|root| root.len() == 1 && root.contains_key("_doc"))
}

/// Raises the mapping limits of the create body `body` to what its mappings need. For an index that exists elsewhere
/// (in a snapshot or on another cluster) and was made without limits: it is created as it is, and takes no field more.
///
/// # Errors
///
/// Those of [`CreateBody::read`].
pub fn raise_limits(body: &mut Value) -> Result<(), IndexError> {
    let parsed = CreateBody::read(body.to_string().as_bytes())?;
    let raised = parsed.mappings.raised_limits(&parsed.settings.limits);
    if raised.is_empty() {
        return Ok(());
    }
    let mut settings = crate::template::body::flatten(&body["settings"]);
    for (name, limit) in raised {
        settings.insert(name.to_owned(), limit.to_string().into());
    }
    body["settings"] = Value::Object(settings.into_iter().collect());
    Ok(())
}

#[cfg(test)]
mod tests;
