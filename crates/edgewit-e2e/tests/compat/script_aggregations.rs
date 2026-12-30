//! Painless scripts in aggregations: as the source of the values, for each value of a field, and `scripted_metric`, as
//! OpenSearch 3.10.1 runs them. Each line of the `.jsonl` files is one search. ADR 0489 has what Edgewit answers otherwise.
//! <https://docs.opensearch.org/3.10/aggregations/metric/scripted-metric/>

use std::fmt::Write as _;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    script_searches::{brief, index},
    script_updates::line,
};

/// What `search`, a body, finds in `index`: its aggregation `a`, or the error.
async fn aggregated(index: &str, search: &str) -> String {
    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(search)).await;
    let shown = match answer.pointer("/aggregations/a") {
        Some(found) => found.clone(),
        None => brief(&answer),
    };
    line((status, shown)).replace(index, "INDEX")
}

#[rstest]
#[case::script_values("given", include_str!("script_aggregations/given.jsonl"))]
#[case::script_values_of_a_field("made", include_str!("script_aggregations/made.jsonl"))]
#[case::script_sources("sources", include_str!("script_aggregations/sources.jsonl"))]
#[case::scripts_of_buckets("pipelines", include_str!("script_aggregations/pipelines.jsonl"))]
#[case::scripted_metric("metric", include_str!("script_aggregations/scripted_metric.jsonl"))]
#[tokio::test]
async fn a_script_aggregates(#[case] name: &str, #[case] searches: &str) {
    let index = index(&format!("script-aggs-{name}")).await;
    let mut answers = Vec::new();
    for search in searches.lines() {
        answers.push(format!("{search}\n  {}", aggregated(&index, search).await));
    }
    delete_index_quietly(&index).await;
    insta::assert_snapshot!(format!("script_aggregates@{name}"), answers.join("\n"));
}

/// How much the words of the documents of a group stand out, by a script.
#[tokio::test]
async fn a_script_weighs_terms() {
    let index = unique_name("script-aggs-heuristic");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"g": {"type": "long"}, "k": {"type": "keyword"}}},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    let mut bulk = String::new();
    for n in 0..12 {
        let words = [(n % 3 == 0, "a"), (n % 2 == 0, "b"), (n > 2, "c")];
        let words = words.iter().filter(|(has, _)| *has).map(|(_, word)| *word);
        let doc = json!({"g": u8::from(n < 7), "k": words.collect::<Vec<_>>()});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{n}\"}}}}\n{doc}").unwrap();
    }
    ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    let mut answers = Vec::new();
    for search in include_str!("script_aggregations/heuristic.jsonl").lines() {
        answers.push(format!("{search}\n  {}", aggregated(&index, search).await));
    }
    delete_index_quietly(&index).await;
    insta::assert_snapshot!("a_script_weighs_terms", answers.join("\n"));
}

/// The searches on an index of three shards, whose results one script puts together.
fn on_shards(id: &str) -> Vec<Value> {
    let metric = |init: &str, map: &str, combine: &str, reduce: &str| {
        json!({"scripted_metric": {
            "init_script": init, "map_script": map, "combine_script": combine, "reduce_script": reduce,
        }})
    };
    let sum = metric(
        "state.sum = 0L",
        "state.sum += doc['n'].value",
        "return state.sum",
        "long sum = 0; for (s in states) { if (s != null) { sum += s } } return sum",
    );
    let newest = metric(
        "state.at = null; state.k = null",
        "def at = doc['at'].value; if (state.at == null || at.isAfter(state.at)) { state.at = at; state.k = doc['k'].value }",
        "return state",
        "def last = null; for (s in states) { if (s != null && s.at != null && (last == null || s.at.isAfter(last.at))) { last = s } } return last",
    );
    let words = metric(
        "state.words = new TreeMap()",
        "state.words.merge(doc['k'].value, 1, (a, b) -> a + b)",
        "return state.words",
        "Map all = new TreeMap(); for (s in states) { for (e in s.entrySet()) { all.merge(e.getKey(), e.getValue(), (a, b) -> a + b) } } return all",
    );
    let stored = json!({"scripted_metric": {
        "map_script": {"id": format!("{id}-map")},
        "combine_script": "return state.n",
        "reduce_script": {"id": format!("{id}-reduce")},
        "params": {"by": 2},
    }});
    let pages = json!({"sources": [{"half": {"terms": {"script": "doc['n'].value < 20 ? 'low' : 'high'"}}}, {"k": {"terms": {"field": "k"}}}]});
    let mut second = pages.clone();
    second["after"] = json!({"half": "high", "k": "b"});
    vec![
        json!({"a": sum}),
        json!({"a": newest}),
        json!({"a": words}),
        json!({"a": stored}),
        json!({"a": {"terms": {"field": "k"}, "aggs": {"sum": sum, "newest": newest}}}),
        json!({"a": {"histogram": {"field": "n", "interval": 15, "extended_bounds": {"min": 0, "max": 60}}, "aggs": {"sum": sum}}}),
        json!({"a": {"terms": {"script": "doc['k'].value + doc['n'].value % 2", "order": {"sum": "desc"}}, "aggs": {"sum": {"sum": {"field": "n"}}}}}),
        json!({"a": {"terms": {"field": "k", "order": {"x": "desc"}}, "aggs": {"x": {"avg": {"script": {"id": format!("{id}-value")}}}}}}),
        json!({"a": {"cardinality": {"field": "k", "script": "_value + doc['n'].value % 3"}}}),
        json!({"a": {"composite": pages}}),
        json!({"a": {"composite": second}}),
        json!({"a": {"multi_terms": {"terms": [{"field": "k"}, {"script": "doc['n'].value % 2 == 0"}], "size": 3}}}),
        json!({"a": {"weighted_avg": {"value": {"script": "doc['n'].value"}, "weight": {"script": "doc['n'].value % 2"}}}}),
        json!({"a": {"histogram": {"field": "n", "interval": 7}, "aggs": {
            "sum": {"sum": {"field": "n"}},
            "each": {"bucket_script": {"buckets_path": {"sum": "sum", "count": "_count"}, "script": {"id": format!("{id}-each")}}},
            "best": {"moving_fn": {"buckets_path": "sum", "window": 3, "script": "MovingFunctions.holt(values, 0.5, 0.2)"}},
            "full": {"bucket_selector": {"buckets_path": {"count": "_count"}, "script": "params.count == 7"}},
        }}}),
    ]
}

#[tokio::test]
async fn scripts_aggregate_several_shards() {
    let index = unique_name("script-aggs-shards");
    let body = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "long"}, "k": {"type": "keyword"}, "at": {"type": "date"}}},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    let mut bulk = String::new();
    for n in 0..40 {
        let k = ["a", "b", "c"][n % 3];
        let doc = json!({"n": n, "k": k, "at": format!("2024-01-01T00:{:02}:00Z", (n * 7) % 41)});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{n}\"}}}}\n{doc}").unwrap();
    }
    ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    let scripts = [
        (
            "map",
            "state.n = (state.n == null ? 0 : state.n) + params.by",
        ),
        (
            "reduce",
            "int all = 0; for (s in states) { all += s } all * params.by",
        ),
        ("value", "doc['n'].value * 2"),
        (
            "each",
            "def each = params.sum / params.count; return Math.round(each)",
        ),
    ];
    for (name, source) in scripts {
        let script = json!({"script": {"lang": "painless", "source": source}});
        let path = format!("/_scripts/{index}-{name}");
        ok("PUT", &path, Some(&script.to_string())).await;
    }
    let mut answers = Vec::new();
    for aggs in on_shards(&index) {
        let search = json!({"size": 0, "aggs": aggs}).to_string();
        let shown = search.replace(&index, "INDEX");
        answers.push(format!("{shown}\n  {}", aggregated(&index, &search).await));
    }
    delete_index_quietly(&index).await;
    for (name, _) in scripts {
        ok("DELETE", &format!("/_scripts/{index}-{name}"), None).await;
    }
    insta::assert_snapshot!("scripts_aggregate_several_shards", answers.join("\n"));
}
