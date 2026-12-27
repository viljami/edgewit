//! The names of all that is counted, with their places in the answer: dots nest.

/// How many pipelines and fields there are of a kind.
pub const INFO: [&str; 27] = [
    "index.sparse.sparse_native_engine_fields",
    "index.sparse.sparse_native_engine_indices",
    "index.sparse.sparse_vector_fields",
    "index.sparse.sparse_vector_indices",
    "processors.ingest.skip_existing_processors",
    "processors.ingest.sparse_encoding_processors",
    "processors.ingest.text_chunking_delimiter_processors",
    "processors.ingest.text_chunking_fixed_char_length_processors",
    "processors.ingest.text_chunking_fixed_token_length_processors",
    "processors.ingest.text_chunking_processors",
    "processors.ingest.text_embedding_processors_in_pipelines",
    "processors.ingest.text_image_embedding_processors",
    "processors.search.agentic.agentic_context_processors",
    "processors.search.agentic.agentic_query_translator_processors",
    "processors.search.hybrid.comb_arithmetic_processors",
    "processors.search.hybrid.comb_geometric_processors",
    "processors.search.hybrid.comb_harmonic_processors",
    "processors.search.hybrid.comb_rrf_processors",
    "processors.search.hybrid.norm_l2_processors",
    "processors.search.hybrid.norm_minmax_processors",
    "processors.search.hybrid.norm_zscore_processors",
    "processors.search.hybrid.normalization_processors",
    "processors.search.hybrid.rank_based_normalization_processors",
    "processors.search.neural_query_enricher_processors",
    "processors.search.neural_sparse_two_phase_processors",
    "processors.search.rerank_by_field_processors",
    "processors.search.rerank_ml_processors",
];

/// How often something ran.
pub const EVENTS: [&str; 50] = [
    "processors.ingest.semantic_field_chunking_executions",
    "processors.ingest.semantic_field_executions",
    "processors.ingest.skip_existing_executions",
    "processors.ingest.skip_existing_lookup_failures",
    "processors.ingest.sparse_encoding_executions",
    "processors.ingest.sparse_encoding_seismic_executions",
    "processors.ingest.text_chunking_delimiter_executions",
    "processors.ingest.text_chunking_executions",
    "processors.ingest.text_chunking_fixed_char_length_executions",
    "processors.ingest.text_chunking_fixed_token_length_executions",
    "processors.ingest.text_embedding_executions",
    "processors.ingest.text_image_embedding_executions",
    "processors.search.agentic.agentic_context_executions",
    "processors.search.agentic.agentic_query_translator_executions",
    "processors.search.hybrid.comb_arithmetic_executions",
    "processors.search.hybrid.comb_geometric_executions",
    "processors.search.hybrid.comb_harmonic_executions",
    "processors.search.hybrid.comb_rrf_executions",
    "processors.search.hybrid.norm_l2_executions",
    "processors.search.hybrid.norm_minmax_executions",
    "processors.search.hybrid.norm_zscore_executions",
    "processors.search.hybrid.normalization_processor_executions",
    "processors.search.hybrid.rank_based_normalization_processor_executions",
    "processors.search.mmr_neural_query_transformer_executions",
    "processors.search.neural_query_enricher_executions",
    "processors.search.neural_sparse_two_phase_executions",
    "processors.search.rerank_by_field_executions",
    "processors.search.rerank_ml_executions",
    "query.agentic.agentic_query_requests",
    "query.hybrid.hybrid_query_fusion_comb_arithmetic_executions",
    "query.hybrid.hybrid_query_fusion_comb_geometric_executions",
    "query.hybrid.hybrid_query_fusion_comb_harmonic_executions",
    "query.hybrid.hybrid_query_fusion_comb_rrf_executions",
    "query.hybrid.hybrid_query_fusion_norm_l2_executions",
    "query.hybrid.hybrid_query_fusion_norm_minmax_executions",
    "query.hybrid.hybrid_query_fusion_norm_rrf_executions",
    "query.hybrid.hybrid_query_fusion_norm_zscore_executions",
    "query.hybrid.hybrid_query_requests",
    "query.hybrid.hybrid_query_with_filter_requests",
    "query.hybrid.hybrid_query_with_fusion_requests",
    "query.hybrid.hybrid_query_with_inner_hits_requests",
    "query.hybrid.hybrid_query_with_pagination_requests",
    "query.neural.neural_query_against_knn_requests",
    "query.neural.neural_query_against_semantic_dense_requests",
    "query.neural.neural_query_against_semantic_sparse_requests",
    "query.neural.neural_query_requests",
    "query.neural_sparse.neural_sparse_query_requests",
    "query.neural_sparse.seismic_query_requests",
    "semantic_highlighting.semantic_highlighting_batch_request_count",
    "semantic_highlighting.semantic_highlighting_request_count",
];

/// How much memory the fields of the type `sparse_vector` take, in megabytes. Edgewit has no such fields.
pub const MEMORY: [&str; 4] = [
    "memory.sparse.clustered_posting_usage",
    "memory.sparse.forward_index_usage",
    "memory.sparse.sparse_memory_usage",
    SHARE,
];

/// The part of the memory of a node, which has no sum.
pub const SHARE: &str = "memory.sparse.sparse_memory_usage_percentage";

/// The version of OpenSearch that every node speaks as, and whether a `hybrid` query may join its scores itself.
pub const VERSION: &str = "cluster_version";
pub const FUSION: &str = "query.hybrid.hybrid_fusion_enabled";
