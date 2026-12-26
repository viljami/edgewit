//! The processors that change the hits of all shards before they are shown: those that join the scores of a `hybrid`.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/search-processors/>

use super::unknown;
use crate::{error::IndexError, ingest::config::Config, search::hybrid::Fusion};

/// What the processor type `config.kind()` does with the scores, from its own options.
pub(super) fn parse(config: &mut Config) -> Result<Box<Fusion>, IndexError> {
    match config.kind() {
        "normalization-processor" => Fusion::normalized(config).map(Box::new),
        "score-ranker-processor" => Fusion::ranked(config).map(Box::new),
        kind => Err(unknown(kind)),
    }
}
