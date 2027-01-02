//! `semantic` (ADR 0510): a text that a model embeds while it is indexed, and that `neural` then searches by its meaning.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/semantic/>
//!
//! The text itself is a field of its `raw_field_type`, `text` when nothing is said, and the options of the field keep what
//! makes it `semantic`. What the model makes of it is in the object beside it that [`Semantic::info`] names.

mod info;
mod model;
mod params;
pub mod request;

use serde_json::{Map, Value};

use super::{FieldType, MappingUpdate, Mappings, Options, Properties, field::parse_field};
use crate::{error::IndexError, ingest::processor::chunker::Chunker, prune::Prune};

pub const SEMANTIC: &str = "semantic";

/// What the object with the embedding of a field is called: this behind the field's name.
const INFO: &str = "_semantic_info";

pub const MODEL: &str = "model_id";
pub const SELECTION: &str = "model_selection";
pub const CHUNKING: &str = "chunking";
pub const INFO_NAME: &str = "semantic_info_field_name";
pub const DENSE: &str = "dense_embedding_config";
pub const SPARSE: &str = "sparse_encoding_config";
pub const ANALYZER: &str = "semantic_field_search_analyzer";
pub const SEARCH_MODEL: &str = "search_model_id";
pub const SKIP: &str = "skip_existing_embedding";
pub const RAW: &str = "raw_field_type";

/// What a mapping says of a `semantic` field.
#[derive(Debug, Clone, Copy)]
pub struct Semantic<'a> {
    path: &'a str,
    params: &'a Map<String, Value>,
}

impl<'a> Semantic<'a> {
    fn text(&self, name: &str) -> Option<&'a str> {
        self.params.get(name)?.as_str()
    }

    /// The path of the field.
    #[must_use]
    pub const fn path(&self) -> &'a str {
        self.path
    }

    /// The model that embeds the texts of documents; empty for a mapping that came without the checks of a request.
    #[must_use]
    pub fn model(&self) -> &'a str {
        self.text(MODEL).unwrap_or_default()
    }

    /// The model that embeds the texts of searches.
    #[must_use]
    pub fn search_model(&self) -> &'a str {
        self.text(SEARCH_MODEL).unwrap_or_else(|| self.model())
    }

    /// The analyzer that finds the words of searches, instead of a model.
    #[must_use]
    pub fn analyzer(&self) -> Option<&'a str> {
        self.text(ANALYZER)
    }

    /// The path of the object that holds what the model makes of the field at `at`, which is [`Semantic::path`], or that
    /// path with the places of objects in their lists.
    #[must_use]
    pub fn info(&self, at: &str) -> String {
        match self.text(INFO_NAME) {
            None => format!("{at}{INFO}"),
            Some(name) => match at.rsplit_once('.') {
                Some((parent, _)) => format!("{parent}.{name}"),
                None => name.to_owned(),
            },
        }
    }

    /// Whether a text is cut into parts, each with an embedding of its own.
    #[must_use]
    pub fn is_chunked(&self) -> bool {
        match self.params.get(CHUNKING) {
            Some(Value::Bool(is_chunked)) => *is_chunked,
            given => given.is_some(),
        }
    }

    /// What cuts a text, one after the other; none for what Edgewit does when nothing is said.
    ///
    /// # Errors
    ///
    /// None for a mapping that was read by [`Mappings::parse`].
    pub fn chunkers(&self) -> Result<Vec<Chunker>, IndexError> {
        let given = self.params.get(CHUNKING).and_then(Value::as_array);
        given.into_iter().flatten().map(params::chunker).collect()
    }

    /// Which words of a sparse embedding are kept.
    ///
    /// # Errors
    ///
    /// None for a mapping that was read by [`Mappings::parse`].
    pub fn prune(&self) -> Result<Prune, IndexError> {
        params::prune(self.params.get(SPARSE))
    }

    /// Whether a text that did not change keeps its embedding.
    #[must_use]
    pub fn skips(&self) -> bool {
        self.params.get(SKIP).and_then(Value::as_bool) == Some(true)
    }
}

/// The `semantic` parameters of the field at `path`.
fn given<'a>(options: &'a Options, path: &str) -> Option<&'a Map<String, Value>> {
    options.get(path)?.get(SEMANTIC)?.as_object()
}

/// Reads the field `name`, whose type is `semantic`.
///
/// # Errors
///
/// OpenSearch's for a parameter that it refuses, and those of the field's `raw_field_type`.
pub(super) fn parse(
    name: &str,
    path: &str,
    params: &Map<String, Value>,
    options: &mut Options,
) -> Result<FieldType, IndexError> {
    let (kept, raw) = params::split(name, params)?;
    let field = parse_field(name, path, &raw.into(), options)?;
    let options = options.entry(path.to_owned()).or_default();
    options.insert(SEMANTIC.to_owned(), kept.into());
    Ok(field)
}

/// Shows the field at `path` as `semantic`, when it is.
pub(super) fn show(options: &Options, path: &str, shown: &mut Map<String, Value>) {
    shown.remove(SEMANTIC);
    if let Some(given) = given(options, path) {
        shown.extend(given.clone());
        shown.insert("type".to_owned(), SEMANTIC.into());
    }
}

impl Mappings {
    /// The `semantic` field at `path`.
    #[must_use]
    pub fn semantic<'a>(&'a self, path: &'a str) -> Option<Semantic<'a>> {
        given(&self.options, path).map(|params| Semantic { path, params })
    }

    /// All of them.
    pub fn semantics(&self) -> impl Iterator<Item = Semantic<'_>> {
        let all = self.options.iter();
        all.filter_map(|(path, options)| {
            let params = options.get(SEMANTIC)?.as_object()?;
            Some(Semantic { path, params })
        })
    }

    /// Whether `update` changes what may not change about them.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` if so.
    pub(super) fn check_semantic(&self, update: &MappingUpdate) -> Result<(), IndexError> {
        let paths = self.options.iter().chain(&update.options);
        let paths = paths.filter(|(_, options)| options.contains_key(SEMANTIC));
        for (path, _) in paths {
            let (from, to) = (self.named_type(path), update.named_type(path));
            let (Some(from), Some(to)) = (from, to) else {
                continue;
            };
            let params = (given(&self.options, path), given(&update.options, path));
            match params {
                (Some(from), Some(to)) => params::unchanged(path, from, to)?,
                (one, other) => {
                    let named = |is_semantic: bool, name| if is_semantic { SEMANTIC } else { name };
                    return Err(changed(
                        path,
                        named(one.is_some(), from),
                        named(other.is_some(), to),
                    ));
                }
            }
        }
        Ok(())
    }

    /// The name of the type of the field at `path`, of a field alias itself too. That of a `semantic` field is the one of its text.
    #[must_use]
    pub fn named_type(&self, path: &str) -> Option<&'static str> {
        name_at(&self.properties, path)
    }
}

impl MappingUpdate {
    /// `refused`, why an index does not take this, as OpenSearch says it of the text of a `semantic` field.
    pub(super) fn of_text(&self, refused: IndexError) -> IndexError {
        let mut fields = self.options.iter().filter_map(|(path, options)| {
            let raw = options.get(SEMANTIC)?.get(RAW)?.as_str()?;
            Some((path, raw))
        });
        let conflict = |path: &str| format!("Mapper for [{path}] conflicts with existing mapper");
        let field = fields.find(|(path, _)| refused.reason.starts_with(&conflict(path)));
        match field {
            Some((path, raw)) => params::refused(path, raw, refused),
            None => refused,
        }
    }

    fn named_type(&self, path: &str) -> Option<&'static str> {
        name_at(&self.properties, path)
    }
}

fn changed(path: &str, from: &str, to: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "mapper [{path}] cannot be changed from type [{from}] to [{to}]"
    ))
}

fn name_at(properties: &Properties, path: &str) -> Option<&'static str> {
    let (first, rest) = path.split_once('.').unwrap_or((path, ""));
    let field = properties.get(first)?;
    if rest.is_empty() {
        return Some(field.name());
    }
    match field.main() {
        FieldType::Object(inner) => name_at(inner, rest),
        _ => name_at(field.fields(), rest),
    }
}

pub use model::Model;

#[cfg(test)]
mod tests;
