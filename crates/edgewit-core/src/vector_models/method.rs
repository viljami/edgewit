//! The `method` of a model: which of the vectors a search compares. A request can leave most of it out.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/knn-methods-engines/#ivf-parameters>

use serde_json::{Map, Value, json};

use super::{encoder::Encoder, invalid};
use crate::{
    error::IndexError,
    mapping::Method,
    vector::{DataType, Space},
};

/// The levels of compression that OpenSearch's engine for models has.
const LEVELS: [&str; 5] = ["1x", "2x", "8x", "16x", "32x"];

/// The levels that its mappings know.
const KNOWN: [&str; 7] = ["1x", "2x", "4x", "8x", "16x", "32x", "64x"];

/// The number that each of them is below.
const MOST_CLUSTERS: i64 = 20_000;

/// How many clusters `ivf` makes when a request does not say.
const CLUSTERS: u64 = 4;

/// The vectors that a model is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Vectors {
    pub dimension: usize,
    pub data_type: DataType,
    pub space: Space,
}

/// How a request wants its vectors kept.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Tuning<'a> {
    pub level: Option<&'a str>,
    pub on_disk: bool,
}

/// A method with all its parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    name: String,
    parameters: Map<String, Value>,
    encoder: Encoder,
    /// What it saves; `None` when nobody can tell.
    pub level: Option<&'static str>,
}

impl Definition {
    /// Completes `given`, or takes OpenSearch's method for what the vectors are `tuned` for.
    ///
    /// # Errors
    ///
    /// OpenSearch's for an encoder that cannot be read, and one that does not do what `tuned` asks for.
    pub(super) fn complete(
        given: Option<&Method>,
        vectors: Vectors,
        tuned: Tuning,
    ) -> Result<Self, IndexError> {
        if tuned.level == Some("4x") {
            return Err(IndexError::mapper_parsing(
                "Lucene is the only engine that supports 4x compression",
            ));
        }
        if let Some(level) = tuned.level.filter(|level| !LEVELS.contains(level)) {
            return Err(invalid(format!(
                "\"faiss\" with \"{}\" data type does not support \"{level}\" compression",
                vectors.data_type.name()
            )));
        }
        let name = given.map_or("ivf", |method| method.name.as_str());
        let mut parameters = given.map_or_else(Map::new, |method| method.parameters.clone());
        let encoder = match parameters.remove("encoder") {
            Some(encoder) => Encoder::parse(&encoder)?,
            None if tuned.on_disk => Encoder::of(tuned.level.unwrap_or("32x")),
            None => Encoder::of(tuned.level.unwrap_or("1x")),
        };
        let level = encoder.level(vectors, name)?;
        encoder.check(vectors.data_type)?;
        if tuned
            .level
            .zip(level)
            .is_some_and(|(asked, is)| asked != is)
        {
            return Err(invalid(
                "Cannot specify an encoder that conflicts with the provided compression level",
            ));
        }
        let packed = matches!(level, Some("8x" | "16x" | "32x"));
        let width = if packed { 256 } else { 100 };
        let defaults = match name {
            "ivf" => vec![("nlist", json!(CLUSTERS)), ("nprobes", json!(1))],
            "hnsw" => vec![
                ("m", json!(16)),
                ("ef_construction", json!(width)),
                ("ef_search", json!(width)),
            ],
            _ => Vec::new(),
        };
        for (name, value) in defaults {
            parameters.entry(name).or_insert(value);
        }
        Ok(Self {
            name: name.to_owned(),
            parameters,
            encoder,
            level,
        })
    }

    /// What is wrong with it for `vectors`, all of it.
    pub(super) fn wrong(&self, vectors: Vectors) -> Vec<String> {
        let mut wrong = Vec::new();
        let Vectors {
            data_type, space, ..
        } = vectors;
        if !space.measures(data_type) || matches!(space, Space::L1 | Space::Linf) {
            wrong.push(format!(
                "\"{}\" with \"faiss\" configuration does not support space type: \"{}\".",
                self.name,
                space.name()
            ));
        }
        if self.name == "ivf" && data_type == DataType::HalfFloat {
            wrong.push(
                "Method \"ivf\" is not supported for vector data type \"HALF_FLOAT\".".into(),
            );
        }
        let limit = |name: &str| match (self.name.as_str(), name) {
            ("ivf", "nlist" | "nprobes") => Some(MOST_CLUSTERS),
            ("hnsw", "m" | "ef_construction" | "ef_search") => Some(i64::MAX),
            _ => None,
        };
        let unknown = self.parameters.keys();
        let unknown = unknown.filter(|name| limit(name).is_none());
        wrong.extend(unknown.map(|name| format!("Unknown parameter '{name}' found")));
        for (name, value) in &self.parameters {
            if let Some(limit) = limit(name) {
                wrong.extend(wrong_number(name, value, &|number| {
                    (1..limit).contains(&number)
                }));
            }
        }
        if !self.encoder.fits(vectors, &self.name) {
            wrong.push(
                "parameter validation failed for MethodComponentContext parameter [encoder]."
                    .into(),
            );
        }
        if self.name != "ivf" && !(self.name == "hnsw" && self.encoder.learns()) {
            wrong.push("Method does not require training.".into());
        }
        wrong
    }

    /// Whether it packs the numbers of vectors.
    pub(super) fn packs(&self) -> bool {
        self.encoder.packs()
    }

    /// Whether Edgewit keeps sketches for it, as for a field with its level of compression.
    pub(super) fn is_sketched(&self) -> bool {
        matches!(self.level, Some("8x" | "16x" | "32x" | "64x"))
    }

    /// How many vectors its encoder learns from at least, which OpenSearch checks before it trains.
    pub(super) fn least(&self) -> u64 {
        self.encoder.least()
    }

    /// How many clusters it makes of the vectors.
    pub(super) fn clusters(&self) -> u64 {
        let clusters = self.parameters.get("nlist");
        clusters.and_then(Value::as_u64).unwrap_or_default()
    }

    /// As a request can give it.
    pub(super) fn shown(&self) -> Value {
        let mut parameters = self.parameters.clone();
        parameters.insert("encoder".to_owned(), self.encoder.shown());
        json!({"name": self.name, "parameters": parameters})
    }
}

/// What is wrong with `value` for the whole number `name`, unless it `fits`.
pub(super) fn wrong_number(
    name: &str,
    value: &Value,
    fits: &dyn Fn(i64) -> bool,
) -> Option<String> {
    match value
        .as_i64()
        .filter(|number| i32::try_from(*number).is_ok())
    {
        None => Some(format!(
            "value is not an instance of Integer for Integer parameter [{name}]."
        )),
        Some(number) if fits(number) => None,
        Some(_) => Some(format!(
            "parameter validation failed for Integer parameter [{name}]."
        )),
    }
}

/// The level of compression that a request calls `name`; `None` for an empty name.
pub(super) fn level(name: &str) -> Result<Option<&str>, IndexError> {
    if name.is_empty() || KNOWN.contains(&name) {
        return Ok(Some(name).filter(|name| !name.is_empty()));
    }
    Err(IndexError::illegal_argument(format!(
        "Invalid compression level: \"[{name}]\""
    )))
}

#[cfg(test)]
mod tests;
