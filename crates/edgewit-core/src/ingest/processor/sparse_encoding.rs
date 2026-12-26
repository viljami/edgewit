//! `sparse_encoding` (ADR 0344): puts beside the texts of a document the words that a model finds in them, each with how
//! much it says, for a `rank_features` field and `neural_sparse`. It does the rest as `text_embedding` does. A list of
//! texts gets a list of `{"sparse_encoding": words}`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/sparse-encoding/>

use super::{
    Step,
    text_embedding::{Makes, parse_for},
};
use crate::{
    error::IndexError,
    ingest::{config::Config, java},
    java_number,
    prune::{Kind, Prune},
};

const RATIO: &str = "prune_ratio";

/// Parses `sparse_encoding`: the options of `text_embedding`, and `prune_type` with `prune_ratio`.
///
/// # Errors
///
/// Those of `text_embedding`, and OpenSearch's for a type that is not known or a ratio that does not go with it.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    parse_for(config, |config| prune(config).map(Makes::Words))
}

fn prune(config: &mut Config) -> Result<Prune, IndexError> {
    let name = config.opt_string("prune_type")?.unwrap_or_default();
    let kind = Kind::named(&name).map_err(|refused| config.failure(&refused.reason))?;
    if kind == Kind::None {
        return match config.take(RATIO) {
            None => Ok(Prune::NONE),
            Some(_) => Err(config
                .failure("prune_ratio field is not supported when prune_type is not provided")),
        };
    }
    let given = java::to_string(&config.value(RATIO)?);
    let ratio = java_number::parse_float(&given).ok_or_else(|| {
        let why = format!("[{RATIO}] property cannot be converted to a double [{given}]");
        config.error(Some(RATIO), why)
    })?;
    Prune::new(kind, ratio).map_err(|refused| config.failure(&refused.reason))
}

#[cfg(test)]
mod tests;
