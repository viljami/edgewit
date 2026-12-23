//! OpenSearch-compatibility tests. Must pass against real OpenSearch and against Edgewit.
//!
//! Snapshots here are recorded from real OpenSearch (`INSTA_UPDATE=always make oracle`), so matching them on
//! Edgewit is the compatibility proof.

#[path = "../common/call.rs"]
mod call;
#[path = "../common/cluster_settings.rs"]
mod cluster_settings;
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
mod analyze;
mod analyze_cjk;
mod analyze_languages;
mod auto_create;
mod bulk;
mod cardinality;
mod cat;
mod cat_cluster;
mod cat_more;
mod cluster_apis;
mod cluster_state;
mod component_templates;
mod composite;
mod create_body;
mod dashboards;
mod dashboards_objects;
mod data_stream;
mod date_formats;
mod debugging;
mod delete;
mod delete_by_query;
mod document_checks;
mod documents;
mod dynamic_detection;
mod dynamic_mapping;
mod dynamic_templates;
mod encoded_names;
mod full_text;
mod fuzzy;
mod generated;
mod generated_aggs;
mod generated_patterns;
mod generated_phrases;
mod generated_sorts;
mod geo_point;
mod grafana;
mod health;
mod health_of;
mod hidden;
mod highlight_keyword;
mod highlight_phrase;
mod index_names;
mod index_settings_common;
mod indexing_pressure;
mod indices;
mod ingest;
mod ingest_parsers;
mod ingest_processors;
mod ip;
mod ism;
mod latest;
mod limits_envelope;
mod limits_mapping;
mod limits_regex;
mod limits_settings;
mod maintenance;
mod mapping_api;
mod mapping_ignore_above;
mod mapping_index_false;
mod mappings;
mod match_fuzziness;
mod mget;
mod msearch;
mod multi_match;
mod multi_terms;
mod nested_aggs;
mod nested_query;
mod nodes_stats;
mod occ;
mod open_close;
mod params;
mod phrase;
mod point_in_time;
mod ppl;
mod protective_settings;
mod ql_functions;
mod query_limits;
mod query_string;
mod query_string_letters;
mod refresh;
mod refresh_interval;
mod regexp;
mod reindex;
mod rollover;
mod rollup_api;
mod root;
mod routing;
mod scroll;
mod search;
mod search_queue;
mod search_timeout;
mod search_url;
mod settings_api;
mod settings_defaults;
mod shards;
mod simple_query_string;
mod slice;
mod sql;
mod sql_cursor;
mod sql_grouped;
mod stats;
mod tasks;
mod templates;
mod term_pattern;
mod text_terms;
mod time_zone;
mod update;
mod update_by_query;
