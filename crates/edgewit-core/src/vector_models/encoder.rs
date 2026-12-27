//! The `encoder` of a method: how it packs the numbers of a vector. What it saves is the model's compression level.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/knn-methods-engines/#supported-faiss-encoders>

use serde_json::{Map, Value, json};

use super::{
    invalid,
    method::{Vectors, wrong_number},
};
use crate::{error::IndexError, vector::DataType};

/// Those that OpenSearch's engine has. The first packs nothing.
const NAMES: [&str; 4] = ["flat", "sq", "pq", "binary"];

/// The bits of a number that `sq` takes, in the order in which OpenSearch lists them.
const BITS: [i64; 4] = [16, 1, 2, 4];

const SUB_VECTORS: &str = "m";
const CODE_SIZE: &str = "code_size";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Encoder {
    name: String,
    parameters: Map<String, Value>,
}

impl Encoder {
    pub fn flat() -> Self {
        Self {
            name: NAMES[0].to_owned(),
            parameters: Map::new(),
        }
    }

    /// Reads `{"name": "pq", "parameters": {…}}`.
    pub fn parse(given: &Value) -> Result<Self, IndexError> {
        let refused = |why: &str| Err(IndexError::mapper_parsing(why));
        let Some(fields) = given.as_object() else {
            return refused("Unable to parse MethodComponent");
        };
        let mut encoder = Self {
            name: String::new(),
            parameters: Map::new(),
        };
        for (key, value) in fields {
            match (key.as_str(), value) {
                ("name", Value::String(name)) => encoder.name.clone_from(name),
                ("name", _) => return refused("Component name should be a string"),
                ("parameters", Value::Object(given)) => encoder.parameters.clone_from(given),
                ("parameters", Value::Null) => {}
                ("parameters", _) => {
                    return refused("Unable to parse parameters for  method component");
                }
                _ => {
                    return refused(&format!(
                        "Invalid parameter for MethodComponentContext: {key}"
                    ));
                }
            }
        }
        if encoder.name.is_empty() {
            return refused("name needs to be set");
        }
        Ok(encoder)
    }

    /// The one that saves as much as `level` says.
    pub fn of(level: &str) -> Self {
        let parameters = match level {
            "2x" => json!({"bits": 16, "type": "fp16", "clip": false}),
            "8x" => json!({"bits": 4}),
            "16x" => json!({"bits": 2}),
            "32x" => json!({"bits": 1}),
            _ => return Self::flat(),
        };
        Self {
            name: "sq".to_owned(),
            parameters: parameters.as_object().cloned().unwrap_or_default(),
        }
    }

    fn number(&self, name: &str) -> Option<i64> {
        self.parameters.get(name)?.as_i64()
    }

    /// Whether it learns from vectors.
    pub fn learns(&self) -> bool {
        self.name == "pq"
    }

    /// How many vectors it learns from at least.
    pub fn least(&self) -> u64 {
        if !self.learns() {
            return 0;
        }
        let bits = self.number(CODE_SIZE);
        bits.map_or(1000, |bits| {
            let bits = u32::try_from(bits).unwrap_or(u32::MAX);
            1_u64.checked_shl(bits).unwrap_or(u64::MAX)
        })
    }

    /// What it saves of `vectors` in `method`; `None` when its parameters do not say.
    pub fn level(
        &self,
        vectors: Vectors,
        method: &str,
    ) -> Result<Option<&'static str>, IndexError> {
        let checked = |name: &'static str| {
            let value = self.parameters.get(name);
            value
                .map(|value| match self.wrong(name, value, vectors, method) {
                    Some(why) => Err(invalid(why)),
                    None => Ok(value.as_i64().unwrap_or_default()),
                })
                .transpose()
        };
        let of_bits = |bits: i64| match bits {
            1 => "32x",
            2 => "16x",
            4 => "8x",
            _ => "2x",
        };
        Ok(match self.name.as_str() {
            "flat" => Some("1x"),
            "sq" => Some(of_bits(self.number("bits").unwrap_or(16))),
            "binary" => checked("bits")?.map(of_bits),
            "pq" => {
                if ![SUB_VECTORS, CODE_SIZE]
                    .iter()
                    .all(|name| self.parameters.contains_key(*name))
                {
                    return Ok(None);
                }
                let (parts, size) = (checked(SUB_VECTORS)?, checked(CODE_SIZE)?);
                let whole = i64::try_from(vectors.dimension * 32).unwrap_or(i64::MAX);
                let packed = parts.zip(size).map(|(parts, size)| parts * size);
                packed.map(|packed| match whole / packed {
                    ..2 => "1x",
                    2..4 => "2x",
                    4..8 => "4x",
                    8..16 => "8x",
                    16..32 => "16x",
                    32..64 => "32x",
                    _ => "64x",
                })
            }
            _ => None,
        })
    }

    /// Refuses the parameters of `sq` that do not go together.
    pub fn check(&self, data_type: DataType) -> Result<(), IndexError> {
        if self.name != "sq" {
            return Ok(());
        }
        let Some(bits) = self.parameters.get("bits") else {
            return if data_type == DataType::Float {
                Err(invalid(format!(
                    "Parameter [bits] is required for encoder [sq] on indices created with version 3.6.0 or later. Supported \
                     values: {BITS:?}"
                )))
            } else {
                Ok(())
            };
        };
        let Some(bits) = bits.as_i64() else {
            return Ok(());
        };
        if !BITS.contains(&bits) {
            return Err(invalid(format!(
                "Unsupported bits value: {bits}. Supported values: {BITS:?}"
            )));
        }
        let only = [("type", "The type parameter"), ("clip", "Clipping")];
        let given = only
            .iter()
            .find(|(name, _)| bits != 16 && self.parameters.contains_key(*name));
        match given {
            Some((name, what)) => Err(invalid(format!(
                "Parameter [{name}] is not supported when [bits={bits}] for encoder [sq]. {what} is only applicable for fp16 \
                 quantization (bits=16)."
            ))),
            None => Ok(()),
        }
    }

    /// What is wrong with the parameter `name`; `None` for nothing.
    fn wrong(&self, name: &str, value: &Value, vectors: Vectors, method: &str) -> Option<String> {
        let number = |fits: &dyn Fn(i64) -> bool| wrong_number(name, value, fits);
        let flag = || (!value.is_boolean()).then(|| format!("[{name}] is not true or false"));
        match (self.name.as_str(), name) {
            ("sq", "bits") => number(&|bits| BITS.contains(&bits)),
            ("binary", "bits") => number(&|bits| [1, 2, 4].contains(&bits)),
            ("sq", "type") => {
                let known = value
                    .as_str()
                    .is_some_and(|name| ["fp16", "bf16"].contains(&name));
                (!known).then(|| format!("[{name}] is not known"))
            }
            ("sq", "clip") | ("binary", "random_rotation" | "enable_adc") => flag(),
            ("pq", SUB_VECTORS) => {
                let dimension = i64::try_from(vectors.dimension).unwrap_or(i64::MAX);
                number(&|parts| (1..1024).contains(&parts) && dimension % parts == 0)
            }
            ("pq", CODE_SIZE) if method == "hnsw" => number(&|size| size == 8),
            ("pq", CODE_SIZE) => number(&|size| (1..128).contains(&size)),
            _ => Some(format!("Unknown parameter '{name}' found")),
        }
    }

    /// Whether `method` can use it for `vectors`.
    pub fn fits(&self, vectors: Vectors, method: &str) -> bool {
        let packs = match self.name.as_str() {
            "flat" => true,
            "sq" => matches!(vectors.data_type, DataType::Float | DataType::HalfFloat),
            name => NAMES.contains(&name) && vectors.data_type == DataType::Float,
        };
        let mut parameters = self.parameters.iter();
        packs && parameters.all(|(name, value)| self.wrong(name, value, vectors, method).is_none())
    }

    pub fn packs(&self) -> bool {
        self.name != NAMES[0]
    }

    pub fn shown(&self) -> Value {
        json!({"name": self.name, "parameters": self.parameters})
    }
}

#[cfg(test)]
mod tests;
