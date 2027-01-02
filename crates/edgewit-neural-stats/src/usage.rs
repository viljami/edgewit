//! What there is to count: each processor and query of neural search.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// Something that is counted: how many pipelines have it, by the name `info`, and how often it ran, by the name `event`.
/// Queries are in no pipeline, so they have no `info`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub info: Option<&'static str>,
    pub event: &'static str,
}

const fn processor(info: &'static str, event: &'static str) -> Usage {
    Usage {
        info: Some(info),
        event,
    }
}

const fn query(event: &'static str) -> Usage {
    Usage { info: None, event }
}

pub const NEURAL: Usage = query("query.neural.neural_query_requests");
pub const NEURAL_VECTOR: Usage = query("query.neural.neural_query_against_knn_requests");
pub const NEURAL_SPARSE: Usage = query("query.neural_sparse.neural_sparse_query_requests");
/// A `neural_sparse` query on a `sparse_vector` field.
pub const SEISMIC: Usage = query("query.neural_sparse.seismic_query_requests");
pub const HYBRID: Usage = query("query.hybrid.hybrid_query_requests");
pub const SEMANTIC_DENSE: Usage =
    query("query.neural.neural_query_against_semantic_dense_requests");
pub const SEMANTIC_SPARSE: Usage =
    query("query.neural.neural_query_against_semantic_sparse_requests");
/// Documents whose `sparse_encoding` fills a `sparse_vector` field.
pub const SEISMIC_ENCODING: Usage = query("processors.ingest.sparse_encoding_seismic_executions");
/// Documents with `semantic` fields, and those of them whose texts were cut. No pipeline names what embeds them.
pub const SEMANTIC: Usage = query("processors.ingest.semantic_field_executions");
pub const SEMANTIC_CHUNKS: Usage = query("processors.ingest.semantic_field_chunking_executions");
const AGENTIC: Usage = query("query.agentic.agentic_query_requests");
const HYBRID_FILTER: Usage = query("query.hybrid.hybrid_query_with_filter_requests");
const HYBRID_PAGES: Usage = query("query.hybrid.hybrid_query_with_pagination_requests");
const HYBRID_INNER: Usage = query("query.hybrid.hybrid_query_with_inner_hits_requests");

/// A processor with the same name in `_processors` and `_executions`.
macro_rules! named {
    ($name:literal) => {
        processor(
            concat!("processors.", $name, "_processors"),
            concat!("processors.", $name, "_executions"),
        )
    };
}

const SKIP_EXISTING: Usage = named!("ingest.skip_existing");

/// What the ingest processor `kind` with the options `config` is counted as.
#[must_use]
pub fn ingest(kind: &str, config: &Map<String, Value>) -> Vec<Usage> {
    let mut found = vec![match kind {
        "text_embedding" => processor(
            "processors.ingest.text_embedding_processors_in_pipelines",
            "processors.ingest.text_embedding_executions",
        ),
        "text_image_embedding" => named!("ingest.text_image_embedding"),
        "sparse_encoding" => named!("ingest.sparse_encoding"),
        "text_chunking" => {
            let algorithm = config.get("algorithm").and_then(Value::as_object);
            let algorithm = algorithm.and_then(|algorithm| algorithm.keys().next());
            return vec![
                named!("ingest.text_chunking"),
                match algorithm.map(String::as_str) {
                    Some("delimiter") => named!("ingest.text_chunking_delimiter"),
                    Some("fixed_char_length") => named!("ingest.text_chunking_fixed_char_length"),
                    _ => named!("ingest.text_chunking_fixed_token_length"),
                },
            ];
        }
        _ => return Vec::new(),
    }];
    if config.get("skip_existing") == Some(&Value::Bool(true)) {
        found.push(SKIP_EXISTING);
    }
    found
}

/// What the processor `kind` of a search pipeline, with the options `config`, is counted as.
#[must_use]
pub fn search(kind: &str, config: &Map<String, Value>) -> Vec<Usage> {
    let mut found = vec![match kind {
        "agentic_query_translator" => named!("search.agentic.agentic_query_translator"),
        "agentic_context" => named!("search.agentic.agentic_context"),
        "neural_query_enricher" => named!("search.neural_query_enricher"),
        "neural_sparse_two_phase_processor" => named!("search.neural_sparse_two_phase"),
        "rerank" if config.contains_key("ml_opensearch") => named!("search.rerank_ml"),
        "rerank" if config.contains_key("by_field") => named!("search.rerank_by_field"),
        "normalization-processor" => processor(
            "processors.search.hybrid.normalization_processors",
            "processors.search.hybrid.normalization_processor_executions",
        ),
        "score-ranker-processor" => processor(
            "processors.search.hybrid.rank_based_normalization_processors",
            "processors.search.hybrid.rank_based_normalization_processor_executions",
        ),
        _ => return Vec::new(),
    }];
    let (norm, combination) = match kind {
        "normalization-processor" => (Some("min_max"), "arithmetic_mean"),
        "score-ranker-processor" => (None, "rrf"),
        _ => return found,
    };
    // Those that the processor names, or else its defaults.
    let technique = |clause: &str| config.get(clause)?.get("technique")?.as_str();
    found.extend(
        match norm.map(|norm| technique("normalization").unwrap_or(norm)) {
            Some("l2") => Some(named!("search.hybrid.norm_l2")),
            Some("min_max") => Some(named!("search.hybrid.norm_minmax")),
            Some("z_score") => Some(named!("search.hybrid.norm_zscore")),
            _ => None,
        },
    );
    found.extend(match technique("combination").unwrap_or(combination) {
        "arithmetic_mean" => Some(named!("search.hybrid.comb_arithmetic")),
        "geometric_mean" => Some(named!("search.hybrid.comb_geometric")),
        "harmonic_mean" => Some(named!("search.hybrid.comb_harmonic")),
        "rrf" => Some(named!("search.hybrid.comb_rrf")),
        _ => None,
    });
    found
}

/// Whether `inner_hits` are asked for anywhere in `query`.
fn has_inner_hits(query: &Value) -> bool {
    match query {
        Value::Object(clauses) => {
            clauses.contains_key("inner_hits") || clauses.values().any(has_inner_hits)
        }
        Value::Array(clauses) => clauses.iter().any(has_inner_hits),
        _ => false,
    }
}

/// What the `query` of a search is counted as when it is a `hybrid` or an `agentic` one.
#[must_use]
pub fn whole(query: &Value) -> Vec<Usage> {
    if query.get("agentic").is_some_and(Value::is_object) {
        return vec![AGENTIC];
    }
    let Some(hybrid) = query.get("hybrid").and_then(Value::as_object) else {
        return Vec::new();
    };
    let is_so = [
        (HYBRID, true),
        (HYBRID_FILTER, hybrid.contains_key("filter")),
        (HYBRID_PAGES, hybrid.contains_key("pagination_depth")),
        (
            HYBRID_INNER,
            hybrid.get("queries").is_some_and(has_inner_hits),
        ),
    ];
    let counted = is_so.into_iter().filter(|(_, is_so)| *is_so);
    counted.map(|(usage, _)| usage).collect()
}

/// How many processors of each kind `pipelines` have in the lists `lists`, where `usage` knows what they are.
pub fn configured<'a>(
    pipelines: impl Iterator<Item = &'a Value>,
    lists: &[&str],
    usage: fn(&str, &Map<String, Value>) -> Vec<Usage>,
) -> BTreeMap<&'static str, u64> {
    let mut counts = BTreeMap::new();
    let none = Map::new();
    for pipeline in pipelines {
        let lists = lists
            .iter()
            .filter_map(|list| pipeline.get(*list)?.as_array());
        let processors = lists.flatten().filter_map(Value::as_object).flatten();
        for (kind, config) in processors {
            let config = config.as_object().unwrap_or(&none);
            for name in usage(kind, config)
                .into_iter()
                .filter_map(|usage| usage.info)
            {
                *counts.entry(name).or_default() += 1;
            }
        }
    }
    counts
}

#[cfg(test)]
mod tests;
