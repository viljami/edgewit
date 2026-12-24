//! Search pipelines as OpenSearch 3.10.1 answers them (ADR 0228): what is stored, what each processor changes, and which
//! pipeline a search runs.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/index/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    stored_scripts::answers,
};

/// `{prefix}-a` and `{prefix}-b` with three and one documents.
async fn trees() -> String {
    let prefix = unique_name("pipe");
    let mappings = json!({"properties": {
        "tags": {"type": "keyword"}, "kind": {"type": "keyword"}, "n": {"type": "integer"},
        "list": {"type": "integer"}, "deep": {"properties": {"x": {"type": "keyword"}}},
    }});
    for index in ["a", "b"] {
        let body = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}, "mappings": mappings});
        ok(
            "PUT",
            &format!("/{prefix}-{index}"),
            Some(&body.to_string()),
        )
        .await;
    }
    for (index, id, document) in [
        (
            "a",
            1,
            json!({"kind": "oak", "n": 1, "tags": "x,y,,", "list": [3, 1, 2], "deep": {"x": "q"}}),
        ),
        (
            "a",
            2,
            json!({"kind": "oak", "n": 2, "tags": "z", "list": [5, 4]}),
        ),
        ("a", 3, json!({"kind": "ash", "n": 3, "list": 7})),
        ("b", 4, json!({"kind": "elm", "n": 4, "tags": "b,a"})),
    ] {
        let path = format!("/{prefix}-{index}/_doc/{id}?refresh=true");
        let (status, _) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    prefix
}

async fn clean(prefix: &str) {
    for index in ["a", "b"] {
        delete_index_quietly(&format!("{prefix}-{index}")).await;
    }
    let _ = call("DELETE", &format!("/_search/pipeline/{prefix}-*"), None).await;
}

#[tokio::test]
async fn a_pipeline_is_kept_shown_and_deleted() {
    let prefix = unique_name("pipe");
    let body = json!({
        "description": "small", "version": 3,
        "request_processors": [
            {"filter_query": {"tag": "f", "description": "d", "query": {"term": {"kind": "oak"}}}},
            {"oversample": {"sample_factor": 2, "ignore_failure": true}},
        ],
        "response_processors": [],
    });
    let shown = answers(
        &prefix,
        &[
            ("GET", "/_search/pipeline/P-a", None),
            ("PUT", "/_search/pipeline/P-a", Some(body)),
            ("GET", "/_search/pipeline/P-a", None),
            ("PUT", "/_search/pipeline/P-b?timeout=30s", Some(json!({}))),
            (
                "PUT",
                "/_search/pipeline/P-c",
                Some(json!({"version": "7"})),
            ),
            (
                "GET",
                "/_search/pipeline/P-a,P-c,P-x?cluster_manager_timeout=30s",
                None,
            ),
            ("GET", "/_search/pipeline/P-*", None),
            ("GET", "/_search/pipeline?filter_path=P-*", None),
            ("DELETE", "/_search/pipeline/P-x", None),
            ("DELETE", "/_search/pipeline/P-a,P-b", None),
            ("DELETE", "/_search/pipeline/P-a?timeout=1m", None),
            ("DELETE", "/_search/pipeline/P-*", None),
            ("DELETE", "/_search/pipeline/P-*", None),
            ("GET", "/_search/pipeline/P-*", None),
            ("PUT", "/_search/pipeline/P-a", None),
            ("GET", "/_search/pipeline/P-a?timeout=1s", None),
        ],
    )
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_wrong_pipeline_is_refused() {
    let prefix = unique_name("pipe");
    let request = |kind: &str, options: Value| json!({"request_processors": [{kind: options}]});
    let response = |kind: &str, options: Value| json!({"response_processors": [{kind: options}]});
    let bodies = [
        json!({"bogus": 1}),
        json!({"description": 3}),
        json!({"version": "a"}),
        json!({"version": 1.5}),
        json!({"request_processors": {}}),
        json!({"phase_results_processors": [{"a": {}}]}),
        request("bogus", json!({})),
        request("truncate_hits", json!({})),
        response("oversample", json!({"sample_factor": 2})),
        request("filter_query", json!({})),
        request("filter_query", json!({"query": 3})),
        request("filter_query", json!({"query": {"term": 3}})),
        request(
            "filter_query",
            json!({"query": {"match_all": {}}, "tag": "t", "a": 1}),
        ),
        request(
            "filter_query",
            json!({"query": {"match_all": {}}, "ignore_failure": "x"}),
        ),
        request(
            "filter_query",
            json!({"query": {"match_all": {}}, "tag": 3}),
        ),
        request("oversample", json!({})),
        request("oversample", json!({"sample_factor": "a"})),
        request("oversample", json!({"sample_factor": 0.5, "tag": "t"})),
        request(
            "oversample",
            json!({"sample_factor": 2, "context_prefix": 3}),
        ),
        response("rename_field", json!({"field": "a"})),
        response("rename_field", json!({"target_field": "a"})),
        response(
            "rename_field",
            json!({"field": "a", "target_field": "b", "ignore_missing": 3}),
        ),
        response("truncate_hits", json!({"target_size": -1})),
        response("truncate_hits", json!({"target_size": "a"})),
        response("collapse", json!({})),
        response("sort", json!({"field": "a", "order": "up"})),
        response("split", json!({"field": "a"})),
        response("split", json!({"separator": "a", "xx": 1})),
    ];
    let requests: Vec<_> = bodies
        .into_iter()
        .map(|body| ("PUT", "/_search/pipeline/P-a", Some(body)))
        .collect();
    assert_json_snapshot!(answers(&prefix, &requests).await);
}

/// The hits with their scores, sources and `fields`, `profile`, and what fails.
const SHOWN: &str = "filter_path=hits,profile,status,error";

#[tokio::test]
async fn processors_change_the_request() {
    let prefix = trees().await;
    let path = format!("/P-a/_search?{SHOWN}");
    let oaks = json!({"filter_query": {"query": {"term": {"kind": "oak"}}}});
    let body = |processors: Value, search: Value| {
        let mut body =
            json!({"_source": false, "search_pipeline": {"request_processors": processors}});
        for (key, value) in search.as_object().unwrap() {
            body[key] = value.clone();
        }
        Some(body)
    };
    let more = |factor: f64| json!({"oversample": {"sample_factor": factor}});
    let shown = answers(
        &prefix,
        &[
            ("POST", &path, body(json!([oaks]), json!({}))),
            (
                "POST",
                &path,
                body(json!([oaks]), json!({"query": {"constant_score": {"filter": {"range": {"n": {"gte": 2}}}, "boost": 3}}})),
            ),
            ("POST", &path, body(json!([more(2.0)]), json!({"size": 1}))),
            ("POST", &path, body(json!([more(1.1)]), json!({"size": 1}))),
            ("POST", &path, body(json!([more(1.0)]), json!({"size": 1}))),
            ("POST", &path, body(json!([more(3.0)]), json!({"size": 0}))),
            ("POST", &path, body(json!([more(2.0), more(1.5)]), json!({"size": 1}))),
            ("POST", &path, body(json!([more(500.0)]), json!({}))),
            (
                "POST",
                &path,
                body(json!([oaks, more(2.0)]), json!({"size": 1, "sort": [{"n": "desc"}]})),
            ),
        ],
    )
    .await;
    clean(&prefix).await;
    assert_json_snapshot!(shown);
}

/// A search that runs `processors` on its answer and is `search` otherwise.
fn answered(processors: &Value, search: &Value) -> Value {
    let mut body = json!({"sort": ["n"], "search_pipeline": {"response_processors": processors}});
    for (key, value) in search.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

/// The answers to searches with these `bodies`.
async fn searched(bodies: Vec<Value>) -> Vec<Value> {
    let prefix = trees().await;
    let path = format!("/P-a/_search?{SHOWN}");
    let requests: Vec<_> = bodies
        .into_iter()
        .map(|body| ("POST", path.as_str(), Some(body)))
        .collect();
    let shown = answers(&prefix, &requests).await;
    clean(&prefix).await;
    shown
}

/// A search for one hit with some of its source and `fields`.
fn small() -> Value {
    json!({"_source": ["kind", "list", "tags"], "size": 1, "fields": ["n"]})
}

#[tokio::test]
async fn processors_rename_fields_and_leave_hits_out() {
    let none = || json!({"_source": false});
    let rename = |options: Value| json!([{"rename_field": options}]);
    let cut = |options: Value| json!([{"truncate_hits": options}]);
    let collapse = |field: &str| json!([{"collapse": {"field": field}}]);
    let all = json!([
        {"collapse": {"field": "kind"}},
        {"rename_field": {"field": "kind", "target_field": "k"}},
        {"truncate_hits": {"target_size": 1}},
    ]);
    let shown = searched(vec![
        answered(
            &rename(json!({"field": "kind", "target_field": "sort_of"})),
            &small(),
        ),
        answered(
            &rename(json!({"field": "n", "target_field": "number"})),
            &small(),
        ),
        answered(
            &rename(json!({"field": "deep.x", "target_field": "x"})),
            &json!({}),
        ),
        answered(
            &rename(json!({"field": "tags", "target_field": "t"})),
            &json!({}),
        ),
        answered(
            &rename(json!({"field": "tags", "target_field": "t"})),
            &json!({"sort": [{"n": "desc"}]}),
        ),
        answered(
            &rename(json!({"field": "zz", "target_field": "t", "ignore_missing": true})),
            &small(),
        ),
        answered(
            &rename(json!({"field": "zz", "target_field": "t", "ignore_failure": true})),
            &small(),
        ),
        answered(&cut(json!({"target_size": 1})), &small()),
        answered(&cut(json!({"target_size": 1})), &none()),
        answered(&cut(json!({"target_size": 0})), &none()),
        answered(&cut(json!({"target_size": 9})), &none()),
        answered(&cut(json!({})), &none()),
        answered(&collapse("kind"), &json!({"_source": "kind"})),
        answered(
            &collapse("kind"),
            &json!({"_source": false, "fields": ["kind"]}),
        ),
        answered(&collapse("tags"), &json!({"_source": "tags"})),
        answered(&collapse("zz"), &none()),
        answered(&all, &json!({"_source": "kind", "size": 3})),
    ])
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn processors_change_lists_and_texts() {
    let fields = || json!({"_source": false, "fields": ["*"]});
    let sort = |options: Value| json!([{"sort": options}]);
    let split = |options: Value| json!([{"split": options}]);
    let parts = json!({
        "field": "tags", "separator": "[,z]", "preserve_trailing": true, "target_field": "parts",
    });
    let down = json!({"field": "list", "order": "desc", "target_field": "down"});
    let shown = searched(vec![
        answered(&sort(json!({"field": "list"})), &small()),
        answered(&sort(down), &json!({"_source": "list"})),
        answered(&sort(json!({"field": "list"})), &fields()),
        answered(&split(json!({"field": "tags", "separator": ","})), &small()),
        answered(&split(parts), &json!({"_source": "tags"})),
        answered(
            &split(json!({"field": "tags", "separator": ","})),
            &fields(),
        ),
        answered(
            &split(json!({"field": "n", "separator": ","})),
            &json!({"_source": "n"}),
        ),
        answered(&split(json!({"field": "n", "separator": ","})), &fields()),
    ])
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn an_answer_is_cut_to_what_was_asked_before_more_was() {
    let both = |over: Value, cut: Value| {
        json!({"_source": false, "size": 1, "sort": ["n"], "search_pipeline": {
            "request_processors": [{"oversample": over}], "response_processors": [{"truncate_hits": cut}],
        }})
    };
    let twice = || json!({"sample_factor": 2});
    let prefixed = || json!({"sample_factor": 2, "context_prefix": "p"});
    let shown = searched(vec![
        both(twice(), json!({})),
        both(prefixed(), json!({"context_prefix": "p"})),
        both(prefixed(), json!({})),
        both(twice(), json!({"target_size": 2})),
    ])
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_search_runs_the_pipeline_it_names_or_that_of_its_indices() {
    let prefix = trees().await;
    let shown = "filter_path=hits.hits._id,status,error";
    let on = |target: &str, tail: &str| format!("{target}/_search?{shown}{tail}");
    let cut =
        |size: u64| json!({"response_processors": [{"truncate_hits": {"target_size": size}}]});
    let paths = [
        on("/P-a", ""),
        on("/P-a", "&search_pipeline=P-two"),
        on("/P-a", "&search_pipeline=_none"),
        on("/P-a", "&search_pipeline=P-x"),
        on("/P-a", "&search_pipeline=P-two&scroll=1m"),
        on("/P-b", ""),
        on("/P-*", ""),
        on("/P-a/_count", "").replace("/_search", ""),
    ];
    let sorted = |own: Value| Some(json!({"sort": ["n"], "search_pipeline": own}));
    let plain = || Some(json!({"sort": ["n"]}));
    let default = |name: Value| Some(json!({"index.search.default_pipeline": name}));
    let settings = "/P-a/_settings?flat_settings=true&filter_path=*.settings.index.search*";
    let requests = [
        ("PUT", "/_search/pipeline/P-one", Some(cut(1))),
        ("PUT", "/_search/pipeline/P-two", Some(cut(2))),
        ("POST", &*paths[1], plain()),
        ("POST", &paths[3], plain()),
        ("POST", &paths[3], Some(json!({"query": {"term": 3}}))),
        ("POST", &paths[4], plain()),
        ("POST", &paths[0], sorted(json!("P-one"))),
        ("POST", &paths[1], sorted(json!("P-one"))),
        ("POST", &paths[1], sorted(cut(1))),
        ("POST", &paths[2], sorted(cut(1))),
        ("POST", &paths[0], sorted(json!(5))),
        ("POST", &paths[0], sorted(json!(null))),
        ("POST", &paths[0], sorted(json!(["P-one"]))),
        ("POST", &paths[0], sorted(json!({"bogus": 1}))),
        ("POST", &paths[7], Some(json!({"search_pipeline": "P-one"}))),
        ("PUT", "/P-a/_settings", default(json!("P-one"))),
        ("GET", settings, None),
        ("POST", &paths[0], plain()),
        ("POST", &paths[1], plain()),
        ("POST", &paths[2], plain()),
        ("POST", &paths[0], sorted(json!("_none"))),
        ("POST", &paths[5], plain()),
        ("POST", &paths[6], plain()),
        ("PUT", "/P-b/_settings", default(json!("P-two"))),
        ("POST", &paths[6], plain()),
        ("PUT", "/P-b/_settings", default(json!("P-one"))),
        ("POST", &paths[6], plain()),
        ("PUT", "/P-a/_settings", default(json!("P-x"))),
        ("POST", &paths[0], plain()),
        ("PUT", "/P-a/_settings", default(json!(null))),
        ("GET", settings, None),
        ("POST", &paths[0], plain()),
    ];
    let shown = answers(&prefix, &requests).await;
    clean(&prefix).await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn each_search_of_several_runs_its_own_pipeline() {
    let prefix = trees().await;
    let cut = json!({"response_processors": [{"truncate_hits": {"target_size": 1}}]});
    let of_index = json!({"index.search.default_pipeline": format!("{prefix}-one")});
    ok(
        "PUT",
        &format!("/_search/pipeline/{prefix}-one"),
        Some(&cut.to_string()),
    )
    .await;
    ok(
        "PUT",
        &format!("/{prefix}-a/_settings"),
        Some(&of_index.to_string()),
    )
    .await;
    let here = json!({"index": format!("{prefix}-a")});
    let twice = json!({"response_processors": [{"truncate_hits": {}}]});
    let lines = [
        here.clone(),
        json!({}),
        here.clone(),
        json!({"search_pipeline": "_none"}),
        here.clone(),
        json!({"search_pipeline": "zz"}),
        here.clone(),
        json!({"search_pipeline": {"request_processors": [{"oversample": {"sample_factor": 2}}]}, "size": 1, "sort": ["n"]}),
        here,
        json!({"search_pipeline": twice}),
        json!({}),
        json!({"query": {"range": {"n": {"gte": 2}}}}),
    ];
    let lines: Vec<String> = lines.iter().map(Value::to_string).collect();
    let body = lines.join("\n") + "\n";
    let path = format!(
        "/{prefix}-a/_msearch?filter_path=responses.hits.hits._id,responses.status,responses.error"
    );
    let (status, answer) = call("POST", &path, Some(&body)).await;
    let text = answer.to_string().replace(&prefix, "P");
    let answer: Value = serde_json::from_str(&text).unwrap();
    clean(&prefix).await;
    assert_json_snapshot!(json!([status.as_u16(), answer]));
}
