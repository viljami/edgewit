//! What a model's registration says about it (`model_config` in OpenSearch), for what the file itself does not.

use serde_json::Value;

use crate::{Error, weights::Activation};

/// How the vectors of all pieces become one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pooling {
    #[default]
    Mean,
    MeanSqrtLen,
    Max,
    WeightedMean,
    Cls,
    LastToken,
}

/// What is said about a model.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config {
    pub pooling: Pooling,
    pub is_normalized: bool,
    pub heads: Option<usize>,
    pub layers: Option<usize>,
    pub epsilon: Option<f32>,
    pub activation: Option<Activation>,
}

impl Config {
    /// Reads a `model_config`.
    ///
    /// # Errors
    ///
    /// It asks for a pooling that Edgewit does not have.
    pub fn read(config: &Value) -> Result<Self, Error> {
        let pooling = match config["pooling_mode"]
            .as_str()
            .map(str::to_uppercase)
            .as_deref()
        {
            None | Some("MEAN") => Pooling::Mean,
            Some("MEAN_SQRT_LEN") => Pooling::MeanSqrtLen,
            Some("MAX") => Pooling::Max,
            Some("WEIGHTED_MEAN") => Pooling::WeightedMean,
            Some("CLS") => Pooling::Cls,
            Some("LAST_TOKEN") => Pooling::LastToken,
            Some(other) => {
                return Err(Error::model(format!(
                    "[pooling_mode] {other} is not supported by Edgewit"
                )));
            }
        };
        let all = config["all_config"].as_str().unwrap_or("{}");
        let all: Value = serde_json::from_str(all).unwrap_or_default();
        let size = |names: [&str; 2]| {
            let found = names.iter().find_map(|name| all[*name].as_u64());
            found.and_then(|size| usize::try_from(size).ok())
        };
        let activation = ["hidden_act", "activation"]
            .iter()
            .find_map(|name| all[*name].as_str());
        Ok(Self {
            pooling,
            is_normalized: config["normalize_result"].as_bool().unwrap_or(false),
            heads: size(["num_attention_heads", "n_heads"]),
            layers: size(["num_hidden_layers", "n_layers"]),
            epsilon: all["layer_norm_eps"].to_string().parse().ok(),
            activation: activation.and_then(|name| match name {
                "gelu" => Some(Activation::Gelu),
                "gelu_new" | "gelu_pytorch_tanh" => Some(Activation::GeluTanh),
                "relu" => Some(Activation::Relu),
                _ => None,
            }),
        })
    }
}

#[cfg(test)]
mod tests;
