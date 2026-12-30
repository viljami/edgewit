//! The `script` processor of search pipelines, as OpenSearch 3.10.1 runs it. ADR 0496 has what Edgewit answers otherwise.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/script-processor/>

use std::fmt::Write as _;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    script_updates::line,
};

/// An index of 12 documents on one shard.
async fn index() -> String {
    let index = unique_name("searchscripts");
    let settings = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}});
    ok("PUT", &format!("/{index}"), Some(&settings.to_string())).await;
    let mut bulk = String::new();
    for id in 0..12 {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{{\"n\":{id}}}").unwrap();
    }
    ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    index
}

/// What a search answers: how many hits there are, what the first one has, and what is told of the search.
fn brief((status, answer): (StatusCode, Value)) -> String {
    if status != StatusCode::OK {
        return line((status, answer));
    }
    let hits = answer["hits"]["hits"].as_array().unwrap();
    let first = hits.first().and_then(Value::as_object);
    let names: Vec<&String> = first.into_iter().flat_map(|hit| hit.keys()).collect();
    let told = json!({
        "first": names,
        "is_early": answer["terminated_early"],
        "is_profiled": answer.get("profile").is_some(),
        "id": first.map(|hit| &hit["_id"]),
        "total": answer["hits"]["total"],
    });
    format!("200 {} hits {told}", hits.len())
}

/// What the searches of `index` answer that run `scripts` first: each with its search and the parameters of its URL.
async fn searched(index: &str, scripts: Vec<(Value, Value, &str)>) -> String {
    let mut answers = Vec::new();
    for (processors, mut search, query) in scripts {
        let pipeline = match processors {
            Value::String(source) => {
                json!({"request_processors": [{"script": {"source": source}}]})
            }
            pipeline => pipeline,
        };
        let told = format!("{pipeline} {search} {query}");
        search["search_pipeline"] = pipeline;
        let path = format!("/{index}/_search{query}");
        let answer = brief(call("POST", &path, Some(&search.to_string())).await);
        answers.push(format!("{told}\n  {}", answer.replace(index, "INDEX")));
    }
    answers.join("\n")
}

/// A script that throws what `told` is.
fn tells(told: &str) -> String {
    format!("throw new IllegalArgumentException('' + ({told}))")
}

#[tokio::test]
async fn a_script_sets_the_options_of_a_search() {
    let index = index().await;
    let all = [
        "ctx._source.size = 2",
        "ctx._source.size += 2",
        "ctx._source.put('size', 1)",
        "ctx._source['from'] = 9",
        "ctx._source.explain = true",
        "ctx._source.version = true",
        "ctx._source.seq_no_primary_term = true",
        "ctx._source.track_scores = true",
        "ctx._source.track_total_hits = 3",
        "ctx._source.track_total_hits = -1",
        "ctx._source.min_score = 2.0f",
        "ctx._source.min_score = Float.NaN",
        "ctx._source.terminate_after = 2",
        "ctx._source.profile = true",
        "ctx._source.size = 0",
        "ctx._source.explain = null; ctx._source.version = null; ctx._source.seq_no_primary_term = null",
    ];
    let mut scripts: Vec<_> = { all.iter() }
        .map(|script| (json!(script), json!({}), ""))
        .collect();
    let size = "ctx._source.size += ctx._source['from']";
    scripts.push((json!(size), json!({"size": 3, "from": 2}), ""));
    scripts.push((json!(size), json!({}), "?size=4&from=1"));
    let off = "ctx._source.profile = false; ctx._source.track_total_hits = 2147483647; ctx._source.terminate_after = 0; ctx._source.seq_no_primary_term = false";
    let on = json!({"profile": true, "track_total_hits": 3, "terminate_after": 3, "seq_no_primary_term": true});
    scripts.push((json!(off), on, ""));
    insta::assert_snapshot!(
        "a_script_sets_the_options_of_a_search",
        searched(&index, scripts).await
    );
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_script_reads_the_options_of_a_search() {
    let index = index().await;
    let options = [
        "from",
        "size",
        "explain",
        "version",
        "seq_no_primary_term",
        "track_scores",
        "track_total_hits",
        "min_score",
        "terminate_after",
        "profile",
    ];
    let each = |option: &&str| format!("ctx._source['{option}'] + ' '");
    let every: Vec<String> = options.iter().map(each).collect();
    let every = tells(&every.join(" + "));
    let given = json!({
        "from": 1, "size": 3, "explain": true, "version": true, "seq_no_primary_term": true, "track_scores": true,
        "track_total_hits": 5, "min_score": 0.5, "terminate_after": 7, "profile": true,
    });
    let scripts = vec![
        (json!(every), json!({}), ""),
        (json!(every), given, ""),
        (
            json!(every),
            json!({"track_total_hits": true}),
            "?size=4&from=2",
        ),
        (json!(every), json!({"track_total_hits": false}), ""),
        (json!(tells("ctx._source.put('size', 1)")), json!({}), ""),
        (
            json!(tells("ctx._source.containsKey('size')")),
            json!({}),
            "",
        ),
        (
            json!(tells("ctx._source.containsKey('version')")),
            json!({}),
            "",
        ),
        (json!(tells("ctx._source instanceof Map")), json!({}), ""),
        (
            json!(tells(
                "ctx._source.isEmpty() + ' ' + ctx._source.getByPath('size')"
            )),
            json!({}),
            "",
        ),
        (json!(tells("ctx.size() + ' ' + params")), json!({}), ""),
    ];
    insta::assert_snapshot!(
        "a_script_reads_the_options_of_a_search",
        searched(&index, scripts).await
    );
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn options_that_a_script_cannot_set() {
    let index = index().await;
    let all = [
        "ctx._source.min_score = 2.0",
        "ctx._source.size = 'a'",
        "ctx._source.size = 2L",
        "ctx._source.size = -5",
        "ctx._source['from'] = -1",
        "ctx._source.explain = 1",
        "ctx._source.profile = 'true'",
        "ctx._source.terminate_after = -1",
        "ctx._source.track_total_hits = -5",
        "ctx._source.query = null",
        "ctx._source.containsKey('zz')",
        "ctx._source[1] = 2",
        "ctx._source.get(1)",
        "ctx._source.size()",
        "ctx._source.keySet()",
        "ctx._source.remove('size')",
        "ctx._source.getOrDefault('size', 1)",
        "ctx._source.merge('size', 1, (a, b) -> a)",
        "ctx._source.each((k, v) -> k.length())",
        "ctx._source.count((k, v) -> true)",
        "ctx.request_context.isEmpty()",
        "ctx.request_context[1] = 1",
        "ctx.a = 1",
        "ctx.remove('_source')",
        "return 1",
        "ctx._source.size",
    ];
    let scripts = all.map(|script| (json!(script), json!({}), ""));
    insta::assert_snapshot!(
        "options_that_a_script_cannot_set",
        searched(&index, scripts.into()).await
    );
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_script_keeps_values_for_later_processors() {
    let index = index().await;
    let run = |before: Value, source: &str, after: Value| {
        let script = json!({"script": {"source": source}});
        let mut request: Vec<Value> = before.as_array().unwrap().clone();
        request.push(script);
        let pipeline = json!({"request_processors": request, "response_processors": after});
        (pipeline, json!({"size": 4}), "")
    };
    let more = || json!([{"oversample": {"sample_factor": 2}}]);
    let named = json!([{"oversample": {"sample_factor": 2, "context_prefix": "p"}}]);
    let cut = || json!([{"truncate_hits": {}}]);
    let two = "ctx.request_context.original_size = 2";
    let kept = json!([{"script": {"source": "ctx.request_context.a = [1, 'x']"}}]);
    let failing = json!([{"script": {"source": "ctx._source.size = 1; throw new Exception('x')", "ignore_failure": true}}]);
    let scripts = vec![
        run(more(), "return;", cut()),
        run(
            more(),
            &tells("ctx.request_context.original_size"),
            json!([]),
        ),
        run(
            named,
            &tells("ctx.request_context['p.original_size']"),
            json!([]),
        ),
        run(more(), two, cut()),
        run(json!([]), two, cut()),
        run(json!([]), &format!("{two}L"), cut()),
        run(json!([]), "ctx.request_context.original_size = -1", cut()),
        run(more(), "ctx.request_context.original_size = null", cut()),
        run(
            kept,
            &tells("ctx.request_context.a + ' ' + ctx.request_context.b"),
            json!([]),
        ),
        run(failing, "ctx._source.size += 1", json!([])),
        run(
            json!([]),
            &tells("ctx.request_context.containsKey('a')"),
            json!([]),
        ),
        run(
            json!([]),
            &tells("ctx.request_context.put('a', 2) + ' ' + ctx.request_context.put('a', 3)"),
            json!([]),
        ),
    ];
    insta::assert_snapshot!(
        "a_script_keeps_values_for_later_processors",
        searched(&index, scripts).await
    );
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn how_a_search_pipeline_defines_a_script() {
    let pipeline = unique_name("searchscripts");
    let path = format!("/_search/pipeline/{pipeline}");
    let gone = unique_name("searchscripts-gone");
    let script = "ctx._source.size = 1";
    let mut answers = Vec::new();
    for options in [
        json!({"source": script}),
        json!({"source": script, "lang": "painless", "params": {"a": 1}, "options": {}}),
        json!({"inline": script}),
        json!({"source": script, "tag": "t", "description": "d", "ignore_failure": true}),
        json!({}),
        json!({"lang": "painless", "tag": "t"}),
        json!({"source": "ctx._source.size = "}),
        json!({"source": "1", "tag": "t"}),
        json!({"id": gone, "tag": "x"}),
        json!({"source": 1}),
        json!({"source": null}),
        json!({"source": "x", "lang": "mustache"}),
        json!({"source": "1", "lang": "zz"}),
        json!({"source": script, "id": "gone"}),
        json!({"params": 3}),
        json!({"source": script, "zz": 3}),
        json!({"source": script, "options": {"a": "b"}}),
    ] {
        let body = json!({"request_processors": [{"script": options}]});
        let (status, answer) = call("PUT", &path, Some(&body.to_string())).await;
        let mut told = line((status, answer));
        if status == StatusCode::OK {
            let (_, kept) = call("GET", &path, None).await;
            told = format!("{told} {}", kept[&pipeline]);
        }
        let told = format!("{options}\n  {told}").replace(&gone, "GONE");
        answers.push(told);
    }
    call("DELETE", &path, None).await;
    insta::assert_snapshot!("how_a_search_pipeline_defines_a_script", answers.join("\n"));
}

#[tokio::test]
async fn a_search_pipeline_runs_the_script_that_is_stored_now() {
    let index = index().await;
    let id = unique_name("searchscripts-stored");
    let stored = format!("/_scripts/{id}");
    let store = async |source: &str| {
        let body = json!({"script": {"lang": "painless", "source": source}}).to_string();
        ok("PUT", &stored, Some(&body)).await;
    };
    store("ctx._source.size = params.n").await;
    let pipeline = format!("/_search/pipeline/{id}");
    let body = json!({"request_processors": [{"script": {"id": id, "params": {"n": 3}}}]});
    ok("PUT", &pipeline, Some(&body.to_string())).await;
    let path = format!("/{index}/_search?search_pipeline={id}");
    let mut answers = vec![brief(call("GET", &path, None).await)];
    store("ctx._source.size = 5").await;
    answers.push(brief(call("GET", &path, None).await));
    ok("DELETE", &stored, None).await;
    answers.push(brief(call("GET", &path, None).await).replace(&id, "SCRIPT"));
    let wrong = json!({"script": {"lang": "painless", "source": "return 1"}}).to_string();
    answers.push(
        line(call("PUT", &format!("{stored}/search"), Some(&wrong)).await).replace(&id, "SCRIPT"),
    );
    insta::assert_snapshot!(
        "a_search_pipeline_runs_the_script_that_is_stored_now",
        answers.join("\n")
    );
    call("DELETE", &pipeline, None).await;
    delete_index_quietly(&index).await;
}
