//! What a node counts of neural search (ADR 0372). The counts are those that OpenSearch 3.10.1 answered to the same requests.

use rstest::{fixture, rstest};
use serde_json::{Map, Value, json};

use crate::setup::{App, app, reason};

const STATS: &str = "/_plugins/_neural/stats";

async fn turn(app: &App, on: bool) {
    let settings = json!({"persistent": {"plugins.neural_search.stats_enabled": on}});
    app.done("PUT /_cluster/settings", settings).await;
}

/// The index `t`, a model, and pipelines that use it, while nothing was counted yet.
#[fixture]
async fn counted(#[future(awt)] app: App) -> App {
    app.model().await;
    let mappings = json!({"properties": {
        "v": {"type": "knn_vector", "dimension": 3}, "s": {"type": "rank_features"}, "n": {"type": "nested"},
    }});
    let settings = json!({"index.knn": true});
    let index = json!({"settings": settings, "mappings": mappings});
    app.done("PUT /t", index).await;
    let embed = json!({"text_embedding": {"model_id": "m", "field_map": {"t": "v"}, "skip_existing": true}});
    let cut = |algorithm: Value| json!({"text_chunking": {"algorithm": algorithm, "field_map": {"t": "c"}}});
    for (name, processors) in [
        (
            "cut",
            json!([cut(json!({"delimiter": {"delimiter": "."}}))]),
        ),
        (
            "embed",
            json!([cut(json!({"fixed_char_length": {"char_limit": 5}})), embed]),
        ),
    ] {
        let path = format!("PUT /_ingest/pipeline/{name}");
        app.done(&path, json!({"processors": processors})).await;
    }
    let norm = |norm: &str, combination: &str| {
        json!([{"normalization-processor": {
            "normalization": {"technique": norm}, "combination": {"technique": combination},
        }}])
    };
    for (name, pipeline) in [
        (
            "whole",
            json!({
                "request_processors": [{"neural_query_enricher": {"default_model_id": "m"}}],
                "phase_results_processors": norm("l2", "harmonic_mean"),
                "response_processors": [{"rerank": {"by_field": {"target_field": "r"}}}],
            }),
        ),
        (
            "ranks",
            json!({"phase_results_processors": [{"score-ranker-processor": {"combination": {"technique": "rrf"}}}]}),
        ),
        (
            "phases",
            json!({"request_processors": [{"neural_sparse_two_phase_processor": {"enabled": true}}]}),
        ),
    ] {
        app.done(&format!("PUT /_search/pipeline/{name}"), pipeline)
            .await;
    }
    let document =
        json!({"t": "text", "v": [1.0, 0.5, -1.25], "r": 1, "n": {"x": 1}, "s": {"a": 1.0}});
    app.call("PUT /t/_doc/1?refresh=true", Some(document)).await;
    turn(&app, true).await;
    app
}

/// The counts that are not zero, by the last part of their names.
async fn counts(app: &App, part: &str) -> Value {
    let path = format!("{STATS}?flat_stat_paths=true&include_metric=false");
    let mut answer = app.seen(&path).await;
    let Value::Object(counts) = answer[part].take() else {
        panic!("{answer}");
    };
    let counts = counts.into_iter().filter(|(_, count)| count != 0);
    let short = |name: String| name.rsplit('.').next().unwrap_or_default().to_owned();
    let counts: Map<_, _> = counts.map(|(name, count)| (short(name), count)).collect();
    Value::Object(counts)
}

fn neural() -> Value {
    json!({"neural": {"v": {"query_text": "a", "model_id": "m", "k": 2}}})
}

fn hybrid(mut others: Value) -> Value {
    others["queries"] =
        json!([{"match": {"t": "text"}}, {"nested": {"path": "n", "query": {"match_all": {}}}}]);
    json!({"query": {"hybrid": others}})
}

#[rstest]
#[case::chunks("PUT /t/_doc/2?pipeline=cut", json!({"t": "a. b"}),
    json!({"text_chunking_executions": 1, "text_chunking_delimiter_executions": 1}))]
#[case::embeddings("PUT /t/_doc/2?pipeline=embed", json!({"t": "hello world"}), json!({
    "text_chunking_executions": 1, "text_chunking_fixed_char_length_executions": 1,
    "text_embedding_executions": 1, "skip_existing_executions": 1,
}))]
#[case::simulated("POST /_ingest/pipeline/cut/_simulate", json!({"docs": [{"_source": {"t": "a"}}, {"_source": {"t": "b"}}]}),
    json!({"text_chunking_executions": 2, "text_chunking_delimiter_executions": 2}))]
#[case::simulated_with_a_model("POST /_ingest/pipeline/embed/_simulate", json!({"docs": [{"_source": {"t": "a"}}]}), json!({
    "text_chunking_executions": 1, "text_chunking_fixed_char_length_executions": 1,
    "text_embedding_executions": 1, "skip_existing_executions": 1,
}))]
#[case::neural("POST /t/_search", json!({"query": neural()}),
    json!({"neural_query_requests": 1, "neural_query_against_knn_requests": 1}))]
#[case::two("POST /t/_search", json!({"query": {"bool": {"should": [neural(), neural()]}}}),
    json!({"neural_query_requests": 2, "neural_query_against_knn_requests": 2}))]
#[case::counting("POST /t/_count", json!({"query": neural()}),
    json!({"neural_query_requests": 1, "neural_query_against_knn_requests": 1}))]
#[case::enriched("POST /t/_search?search_pipeline=whole", json!({"query": {"neural": {"v": {"query_text": "a", "k": 2}}}}), json!({
    "neural_query_requests": 1, "neural_query_against_knn_requests": 1, "neural_query_enricher_executions": 1,
    "rerank_by_field_executions": 1,
}))]
#[case::no_model("POST /t/_search", json!({"query": {"neural": {"v": {"query_text": "a", "model_id": "nope", "k": 2}}}}),
    json!({"neural_query_requests": 1}))]
#[case::sparse("POST /t/_search?search_pipeline=phases", json!({"query": {"neural_sparse": {"s": {"query_tokens": {"a": 1.0}}}}}),
    json!({"neural_sparse_query_requests": 1, "neural_sparse_two_phase_executions": 1}))]
#[case::hybrid("POST /t/_search", hybrid(json!({})), json!({"hybrid_query_requests": 1}))]
#[case::normalized("POST /t/_search?search_pipeline=whole", hybrid(json!({})), json!({
    "hybrid_query_requests": 1, "normalization_processor_executions": 1, "norm_l2_executions": 1,
    "comb_harmonic_executions": 1, "neural_query_enricher_executions": 1, "rerank_by_field_executions": 1,
}))]
#[case::ranked("POST /t/_search?search_pipeline=ranks", hybrid(json!({"filter": {"match_all": {}}, "pagination_depth": 5})), json!({
    "hybrid_query_requests": 1, "hybrid_query_with_filter_requests": 1, "hybrid_query_with_pagination_requests": 1,
    "rank_based_normalization_processor_executions": 1, "comb_rrf_executions": 1,
}))]
#[case::nothing_found("POST /t/_search?search_pipeline=ranks", hybrid(json!({"filter": {"match": {"t": "nope"}}})),
    json!({"hybrid_query_requests": 1, "hybrid_query_with_filter_requests": 1}))]
#[case::not_hybrid("POST /t/_search?search_pipeline=ranks", json!({"query": {"match": {"t": "hybrid"}}}), json!({}))]
#[tokio::test]
async fn what_runs_is_counted(
    #[future(awt)] counted: App,
    #[case] request: &str,
    #[case] body: Value,
    #[case] expected: Value,
) {
    let (_, answer) = counted.call(request, Some(body)).await;
    assert_eq!(counts(&counted, "all_nodes").await, expected, "{answer}");
}

#[rstest]
#[tokio::test]
async fn processors_are_counted_in_the_stored_pipelines(#[future(awt)] counted: App) {
    let mut info = counts(&counted, "info").await;
    assert_eq!(info["cluster_version"].take(), "3.10.1");
    assert_eq!(
        info,
        json!({
            "cluster_version": null, "hybrid_fusion_enabled": false,
            "text_chunking_processors": 2, "text_chunking_delimiter_processors": 1,
            "text_chunking_fixed_char_length_processors": 1,
            "text_embedding_processors_in_pipelines": 1, "skip_existing_processors": 1,
            "neural_query_enricher_processors": 1, "neural_sparse_two_phase_processors": 1,
            "normalization_processors": 1, "norm_l2_processors": 1, "comb_harmonic_processors": 1,
            "rank_based_normalization_processors": 1, "comb_rrf_processors": 1,
            "rerank_by_field_processors": 1,
        })
    );
}

/// Off, there is nothing to see, and what was counted is forgotten.
#[rstest]
#[tokio::test]
async fn nothing_is_counted_while_it_is_off(#[future(awt)] counted: App) {
    let search = json!({"query": neural()});
    counted.done("POST /t/_search", search.clone()).await;
    turn(&counted, false).await;
    for path in [STATS, &format!("{STATS}/nope")] {
        let (status, answer) = counted.call(&format!("GET {path}"), None).await;
        assert_eq!((status, answer), (403, json!("Stats endpoint is disabled")));
    }
    counted.done("POST /t/_search", search).await;
    turn(&counted, true).await;
    assert_eq!(counts(&counted, "all_nodes").await, json!({}));
}

#[rstest]
#[case::one(
    "/nope?x=1",
    "request [/_plugins/_neural/stats/nope] contains unrecognized stat: [nope]"
)]
#[case::parameter(
    "?x=1",
    "request [/_plugins/_neural/stats] contains unrecognized parameter: [x]"
)]
#[case::several(
    "/a.b,Nope",
    "request [/_plugins/_neural/stats/a.b,Nope] contains unrecognized stats: [a.b], [nope]"
)]
#[case::option(
    "?include_info=maybe",
    "Failed to parse value [maybe] as only [true] or [false] are allowed."
)]
#[tokio::test]
async fn wrong_requests_are_refused(
    #[future(awt)] counted: App,
    #[case] rest: &str,
    #[case] why: &str,
) {
    let (status, answer) = counted.call(&format!("GET {STATS}{rest}"), None).await;
    assert_eq!((status, reason(&answer)), (400, why));
}
