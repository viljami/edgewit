//! The `knn_vector` field type (ADR 0187). Edgewit compares a query with every vector or its sketch, so what tunes the
//! structures that OpenSearch builds is checked, kept and shown, and changes nothing else.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/knn-vector/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::Options;
use crate::{
    analysis::params,
    document,
    error::{ErrorKind, IndexError},
    vector::{
        DataType, Space,
        read::{self, Refusal},
        space,
    },
};

mod method;
mod model;

pub use method::Method;
use model::OfModel;

/// What a field name may not have.
const FORBIDDEN: [char; 10] = [' ', '"', '*', '\\', '<', '|', ',', '>', '/', '?'];

const MODES: [&str; 2] = ["in_memory", "on_disk"];

const COMPRESSION_LEVELS: [&str; 6] = ["1x", "2x", "4x", "8x", "16x", "32x"];

/// The levels of compression that a sketch serves. The others leave so much of a vector that comparing it whole is as good.
const SKETCHED: [&str; 3] = ["8x", "16x", "32x"];

pub const ENGINES: [&str; 3] = ["faiss", "lucene", "nmslib"];

/// The most dimensions that OpenSearch's engines take.
const MAX_DIMENSION: usize = 16_000;

/// What compares the vectors of an index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchedBy {
    /// Scripts alone, without `index.knn: true`.
    #[default]
    Scripts,
    /// The `knn` query too.
    Nearness,
}

/// A `knn_vector` field's parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnnField {
    /// 0 until it is given.
    dimension: usize,
    #[serde(default)]
    data_type: DataType,
    /// The trained model that says what the field does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<OfModel>,
    /// As given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    space_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compression_level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    method: Option<Method>,
    #[serde(skip)]
    pub searched_by: SearchedBy,
}

impl KnnField {
    /// How many dimensions its vectors have.
    #[must_use]
    pub fn dimension(&self) -> usize {
        self.trained()
            .map_or(self.dimension, |model| model.dimension)
    }

    /// What the numbers of its vectors are.
    #[must_use]
    pub fn data_type(&self) -> DataType {
        self.trained()
            .map_or(self.data_type, |model| model.data_type)
    }

    /// How the nearness of its vectors is measured.
    #[must_use]
    pub fn space(&self) -> Space {
        if let Some(model) = self.trained() {
            return model.space;
        }
        let of_method = self.method.as_ref().and_then(|method| method.space);
        let own = self.space_type.as_deref().and_then(Space::named);
        of_method
            .or(own)
            .unwrap_or_else(|| Space::default_of(self.data_type))
    }

    /// Whether a sketch of each vector is kept, and compared before the vectors: what reads little of the disk, for fields
    /// that ask for it with `mode` or `compression_level`. [`Self::bind`] sees to it that sketches can tell its distances.
    #[must_use]
    pub fn is_sketched(&self) -> bool {
        if let Some(model) = self.trained() {
            return model.sketched;
        }
        match self.compression_level.as_deref() {
            None => self.mode.as_deref() == Some("on_disk"),
            Some(level) => SKETCHED.contains(&level),
        }
    }

    /// The engine that it names.
    fn engine(&self) -> &str {
        let of_method = self
            .method
            .as_ref()
            .and_then(|method| method.engine.as_deref());
        of_method.or(self.engine.as_deref()).unwrap_or("faiss")
    }

    /// Whether a distance or score that a query gives as the limit is within it, as it is for one of OpenSearch's engines
    /// and not for the other.
    #[must_use]
    pub fn limits_are_within(&self) -> bool {
        self.engine() == "lucene"
    }

    /// The vector `value` of a document, whose field is at `path`.
    ///
    /// # Errors
    ///
    /// Those of [`read::document`], and OpenSearch's for a vector without a direction in a space that compares directions
    /// and for a field whose model is not trained.
    pub fn read(&self, path: &str, value: &Value) -> Result<Vec<f32>, Refusal> {
        self.ready().map_err(|cause| Refusal {
            cause: cause.into(),
            shown: Some(document::preview(value)),
        })?;
        let vector = read::document(path, (self.data_type(), self.dimension()), value)?;
        if self.space() == Space::Cosine && self.searched_by == SearchedBy::Nearness {
            has_direction(&vector).map_err(|cause| Refusal {
                cause: cause.into(),
                shown: value.as_str().map(str::to_owned),
            })?;
        }
        Ok(vector)
    }

    /// Sets the parameter `param` of the field `name` from `value`; `false` for one that the type does not have.
    pub(super) fn set(
        &mut self,
        (param, value): (&str, &Value),
        name: &str,
        options: (&mut Options, &str),
    ) -> Result<bool, IndexError> {
        const OWN: [&str; 8] = [
            "dimension",
            "data_type",
            "space_type",
            "engine",
            "method",
            "model_id",
            "doc_values",
            "store",
        ];
        if value.is_null() && OWN.contains(&param) {
            return Err(IndexError::mapper_parsing(format!(
                "[{param}] on mapper [{name}] of type [knn_vector] must not have a [null] value"
            )));
        }
        let text = params::text(value);
        match param {
            "dimension" => self.dimension = dimension(name, &text)?,
            "data_type" => self.data_type = data_type_named(&text)?,
            "space_type" => {
                self.space_type = (text != "undefined").then_some(text);
                self.space_type.as_deref().map(space_named).transpose()?;
            }
            "mode" => {
                self.mode = one_of(param, value, &MODES, "null, in_memory, on_disk")?;
            }
            "compression_level" => {
                let shown = ", 1x, 2x, 4x, 8x, 16x, 32x";
                self.compression_level = one_of(param, value, &COMPRESSION_LEVELS, shown)?;
            }
            "engine" if ENGINES.contains(&text.as_str()) => self.engine = Some(text),
            "engine" => {
                return Err(IndexError::illegal_argument(format!(
                    "Invalid engine type: {text}. If an engine definition for this name exists, it may have failed to load; \
                     check startup warnings."
                )));
            }
            "method" => self.method = Some(Method::parse(value)?),
            "model_id" => self.model = Some(OfModel::named(text)),
            "index" if value.is_null() => {}
            // Only the values that are no default are shown.
            "index" | "doc_values" | "store" => {
                let on = text.parse::<bool>().map_err(|_| {
                    IndexError::illegal_argument(format!(
                        "Failed to parse value [{text}] as only [true] or [false] are allowed."
                    ))
                })?;
                if on && param != "index" {
                    let (options, path) = options;
                    let options = options.entry(path.to_owned()).or_default();
                    options.insert(param.to_owned(), true.into());
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The field `name` with all its parameters set.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a name that vectors may not have, and for one without a dimension.
    pub(super) fn check(&self, name: &str) -> Result<(), IndexError> {
        if let Some(bad) = name.chars().find(|char| FORBIDDEN.contains(char)) {
            return Err(IndexError::illegal_argument(format!(
                "Vector field name must not include invalid characters of [' ', '\"', '*', '\\', '<', '|', ',', '>', '/', \
                 '?']. Provided field name=[{name}] had a disallowed character [{bad}]"
            )));
        }
        self.check_model(name)?;
        if self.dimension == 0 && self.model.is_none() {
            return Err(IndexError::illegal_argument(format!(
                "Dimension value missing for vector: {name}"
            )));
        }
        Ok(())
    }

    /// Tells the field `name` what searches it.
    ///
    /// # Errors
    ///
    /// OpenSearch's for parameters that do not go with that, or with each other.
    pub(super) fn bind(&mut self, name: &str, by: SearchedBy) -> Result<(), IndexError> {
        self.searched_by = by;
        let is_tuned = self.mode.is_some() || self.compression_level.is_some();
        if by == SearchedBy::Scripts {
            if self.method.is_some() || self.model.is_some() {
                return Err(IndexError::illegal_argument(
                    "Cannot set modelId or method parameters when index.knn setting is false",
                ));
            }
            if is_tuned {
                return Err(IndexError::mapper_parsing(format!(
                    "Compression and mode can not be specified in a flat mapping configuration for field: {name}"
                )));
            }
            return Ok(());
        }
        if self.model.is_some() {
            if is_tuned {
                return Err(IndexError::mapper_parsing(format!(
                    "Compression and mode can not be specified in a model mapping configuration for field: {name}"
                )));
            }
            return Ok(());
        }
        if self.data_type != DataType::Float {
            let given = [
                ("Mode", &self.mode),
                ("Compression", &self.compression_level),
            ];
            if let Some((what, _)) = given.iter().find(|(_, given)| given.is_some()) {
                return Err(IndexError::mapper_parsing(format!(
                    "{what} cannot be used for non-float data type for field {name}"
                )));
            }
        }
        self.check_space()?;
        if self.data_type == DataType::Binary && !self.dimension.is_multiple_of(8) {
            return Err(invalid(
                "Dimension should be multiply of 8 for binary vector data type",
            ));
        }
        if self.dimension > MAX_DIMENSION {
            return Err(invalid(&format!(
                "Dimension value cannot be greater than {MAX_DIMENSION} for vector with engine: {}",
                self.engine()
            )));
        }
        if self.compression_level.as_deref() == Some("4x")
            && self.engine.as_deref() == Some("faiss")
        {
            return Err(IndexError::mapper_parsing(
                "Lucene is the only engine that supports 4x compression",
            ));
        }
        self.method
            .as_ref()
            .map_or(Ok(()), |method| method.check(is_tuned))
    }

    /// Whether its engine has its space.
    fn check_space(&self) -> Result<(), IndexError> {
        let space = self.space();
        let own = self.space_type.as_deref().and_then(Space::named);
        if let Some(own) = own.filter(|own| *own != space) {
            return Err(IndexError::mapper_parsing(format!(
                "Cannot specify conflicting space types: \"[{}]\" \"[{}]\"",
                space.name(),
                own.name()
            )));
        }
        if !space.measures(self.data_type) {
            return Err(IndexError::illegal_argument(format!(
                "Space type [{}] is not supported with [{}] data type",
                space.name(),
                self.data_type.name()
            )));
        }
        let is_flat = self.method.as_ref().is_some_and(Method::is_flat);
        if matches!(space, Space::L1 | Space::Linf) && !is_flat {
            return Err(invalid(&format!(
                "\"hnsw\" with \"{}\" configuration does not support space type: \"{}\".",
                self.engine(),
                space.name()
            )));
        }
        Ok(())
    }

    /// The parameters that an existing field keeps, as OpenSearch shows them when they would change.
    pub(super) fn fixed_params(&self) -> Vec<(&'static str, String)> {
        let shown =
            |given: &Option<String>, none: &str| given.as_deref().unwrap_or(none).to_owned();
        let method = self.method.as_ref().map(|method| method.name.clone());
        let model = self.model.as_ref().map(|model| model.id.clone());
        vec![
            ("dimension", self.dimension.to_string()),
            ("data_type", self.data_type.name().to_uppercase()),
            ("model_id", shown(&model, "null")),
            ("method", shown(&method, "null")),
            ("mode", shown(&self.mode, "null")),
            ("compression_level", shown(&self.compression_level, "")),
            ("space_type", shown(&self.space_type, "undefined")),
            ("engine", shown(&self.engine, "undefined")),
        ]
    }

    /// The field as `GET /{index}/_mapping` shows it.
    pub(super) fn render(&self) -> Value {
        let mut out = Map::new();
        let mut show = |name: &str, value: Option<Value>| {
            if let Some(value) = value {
                out.insert(name.to_owned(), value);
            }
        };
        let text = |given: &Option<String>| given.as_deref().map(Value::from);
        show("type", Some("knn_vector".into()));
        show(
            "doc_values",
            (self.searched_by == SearchedBy::Scripts).then_some(true.into()),
        );
        let model = self.model.as_ref().map(|model| model.id.as_str());
        show("model_id", model.map(Value::from));
        show("dimension", model.is_none().then(|| self.dimension.into()));
        let data_type =
            (self.data_type != DataType::Float).then(|| self.data_type.name().to_uppercase());
        show("data_type", data_type.map(Value::from));
        let method = self.method.as_ref();
        show("method", method.map(|method| method.render(self.space())));
        show("mode", text(&self.mode));
        show("compression_level", text(&self.compression_level));
        show("space_type", text(&self.space_type));
        show("engine", text(&self.engine));
        out.into()
    }
}

/// Refuses a vector that points nowhere.
///
/// # Errors
///
/// OpenSearch's, for a vector of zeros and for one so short that its length is none.
pub fn has_direction(vector: &[f32]) -> Result<(), IndexError> {
    if vector.iter().all(|number| *number == 0.0) {
        return Err(IndexError::illegal_argument(
            "zero vector is not supported when space type is [cosinesimil]",
        ));
    }
    has_length(vector)
}

/// Refuses a vector without a length.
///
/// # Errors
///
/// OpenSearch's.
pub fn has_length(vector: &[f32]) -> Result<(), IndexError> {
    if space::square(vector) == 0.0 {
        return Err(IndexError::illegal_argument(
            "Cannot normalize a zero-length vector",
        ));
    }
    Ok(())
}

/// OpenSearch's error for parameters that do not go together.
fn invalid(why: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ValidationException,
        format!("Validation Failed: 1: {why};"),
    )
}

fn dimension(name: &str, text: &str) -> Result<usize, IndexError> {
    let given: i32 = text.parse().map_err(|_| {
        IndexError::illegal_argument(format!(
            "Unable to parse [dimension] from provided value [{text}] for vector [{name}]"
        ))
    })?;
    let above_zero = usize::try_from(given)
        .ok()
        .filter(|dimension| *dimension > 0);
    above_zero.ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "Dimension value must be greater than 0 for vector: {name}"
        ))
    })
}

/// What the numbers of vectors are, by the name that a mapping has for it.
///
/// # Errors
///
/// OpenSearch's for another name.
pub fn data_type_named(text: &str) -> Result<DataType, IndexError> {
    let is_it = |(name, _): &&(&str, DataType)| text.eq_ignore_ascii_case(name);
    let spelled = DataType::NAMES.iter().find(is_it);
    spelled.map(|(_, data_type)| *data_type).ok_or_else(|| {
        let names: Vec<&str> = DataType::NAMES.iter().map(|(name, _)| *name).collect();
        IndexError::illegal_argument(format!(
            "Invalid value provided for [data_type] field. Supported values are [{}]",
            names.join(",")
        ))
    })
}

/// How nearness is measured, by the name that a mapping has for it.
///
/// # Errors
///
/// OpenSearch's for another name.
pub fn space_named(name: &str) -> Result<Space, IndexError> {
    Space::named(name).ok_or_else(|| {
        let names: Vec<&str> = Space::ALL.into_iter().map(Space::name).collect();
        IndexError::illegal_argument(format!(
            "Unable to find space: {name} . Valid values are: [{}]",
            names.join(", ")
        ))
    })
}

/// `value` when it is one of `known`; `None` when it is not given.
fn one_of(
    param: &str,
    value: &Value,
    known: &[&str],
    shown: &str,
) -> Result<Option<String>, IndexError> {
    let text = params::text(value);
    if value.is_null() || text.is_empty() {
        return Ok(None);
    }
    if known.contains(&text.as_str()) {
        return Ok(Some(text));
    }
    Err(IndexError::mapper_parsing(format!(
        "Unknown value [{text}] for field [{param}] - accepted values are [{shown}]"
    )))
}

#[cfg(test)]
mod tests;
