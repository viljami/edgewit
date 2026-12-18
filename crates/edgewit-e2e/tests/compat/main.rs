//! OpenSearch-compatibility tests. Must pass against real OpenSearch and against Edgewit.
//!
//! Snapshots here are recorded from real OpenSearch (`INSTA_UPDATE=always make oracle`), so matching them on
//! Edgewit is the compatibility proof.

#[path = "../common/call.rs"]
mod call;
#[path = "../common/index.rs"]
mod index;
#[path = "../common/rejection.rs"]
mod rejection;
#[path = "../common/response.rs"]
mod response;
#[path = "../common/transcript.rs"]
mod transcript;

mod aggregations;
mod aliases;
mod bulk;
mod cardinality;
mod cat;
mod cat_more;
mod cluster_apis;
mod create_body;
mod dashboards;
mod dashboards_objects;
mod delete;
mod delete_by_query;
mod document_checks;
mod documents;
mod dynamic_mapping;
mod encoded_names;
mod full_text;
mod generated;
mod generated_aggs;
mod generated_patterns;
mod generated_phrases;
mod generated_sorts;
mod grafana;
mod health;
mod index_names;
mod indices;
mod ism;
mod latest;
mod mapping_api;
mod mappings;
mod mget;
mod msearch;
mod multi_match;
mod nodes_stats;
mod params;
mod phrase;
mod query_string;
mod refresh;
mod reindex;
mod rollover;
mod rollup_api;
mod root;
mod search;
mod settings_api;
mod shards;
mod stats;
mod templates;
mod term_pattern;
mod update;
mod update_by_query;
