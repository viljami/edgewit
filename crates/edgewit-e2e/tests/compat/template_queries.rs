//! `template` queries, whose places a search pipeline fills, as OpenSearch 3.10.1 answers them (ADR 0502).
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/template/>

use std::fmt::Write;

use insta::assert_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    script_searches::brief,
    script_updates::line,
};

/// What the script of the pipeline keeps, each under its name.
const KEPT: [(&str, &str); 7] = [
    ("x", "'a'"),
    ("n", "2"),
    ("list", "['a', 'b']"),
    ("clause", "['term': ['k': 'b']]"),
    ("field", "'k'"),
    ("quote", "'a\"b'"),
    ("nothing", "null"),
];

/// An index and a search pipeline, which have the same name.
struct Place(String);

impl Place {
    async fn new() -> Self {
        let name = unique_name("template-queries");
        let mappings = json!({"properties": {
            "k": {"type": "keyword"}, "n": {"type": "integer"}, "t": {"type": "text"}, "q": {"type": "percolator"},
            "o": {"type": "nested", "properties": {"k": {"type": "keyword"}}},
        }});
        let settings = json!({"number_of_shards": 1, "number_of_replicas": 0});
        put_index(
            &name,
            Some(&json!({"settings": settings, "mappings": mappings})),
        )
        .await;
        let mut bulk = String::new();
        for (id, document) in [
            (
                1,
                json!({"k": "a", "n": 1, "t": "red wine", "o": [{"k": "a"}]}),
            ),
            (
                2,
                json!({"k": "b", "n": 2, "t": "white wine", "o": [{"k": "b"}]}),
            ),
            (3, json!({"k": "${x}", "n": 3, "t": "beer"})),
        ] {
            let action = json!({"index": {"_id": id.to_string()}});
            writeln!(bulk, "{action}\n{document}").unwrap();
        }
        let path = format!("/{name}/_bulk?refresh=true");
        ok("POST", &path, Some(&bulk)).await;
        let puts = KEPT.map(|(name, value)| format!("ctx.request_context.put('{name}', {value});"));
        let script = json!({"script": {"source": puts.concat()}});
        let pipeline = json!({"request_processors": [script]}).to_string();
        let path = format!("/_search/pipeline/{name}");
        ok("PUT", &path, Some(&pipeline)).await;
        Self(name)
    }

    /// What each of `searches` answers: a line for each.
    async fn shown(&self, params: &str, searches: impl IntoIterator<Item = Value>) -> String {
        let mut shown = String::new();
        for search in searches {
            let mut body = search.clone();
            body["_source"] = json!(false);
            let path = format!("/{}/_search{params}", self.0);
            let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
            let mut found = brief(&answer);
            if let Some(aggs) = answer.get("aggregations") {
                found["aggregations"] = aggs.clone();
                // OpenSearch gives an aggregation an empty one when it fills a query in it (ADR 0502).
                for agg in found["aggregations"].as_object_mut().unwrap().values_mut() {
                    let agg = agg.as_object_mut().unwrap();
                    if agg.get("meta") == Some(&json!({})) {
                        agg.remove("meta");
                    }
                }
            }
            let found = line((status, found)).replace(&self.0, "INDEX");
            writeln!(shown, "{search}\n  {found}").unwrap();
        }
        shown
    }

    async fn delete(self) {
        delete_index_quietly(&self.0).await;
        let path = format!("/_search/pipeline/{}", self.0);
        call("DELETE", &path, None).await;
    }
}

fn queries() -> Vec<Value> {
    let templates = [
        json!({"term": {"k": "a"}}),
        json!({"term": {"k": "${x}"}}),
        json!({"term": {"k": {"value": "${x}", "boost": "${n}"}}}),
        json!({"terms": {"k": "${list}"}}),
        json!({"terms": {"k": ["${x}", "b"]}}),
        json!({"bool": {"must": "${clause}"}}),
        json!({"range": {"n": {"gte": "${n}"}}}),
        json!({"term": {"${field}": "a"}}),
        json!({"term": {"k": "${quote}"}}),
        json!({"match": {"t": "wine"}}),
        json!({"template": {"term": {"k": "${x}"}}}),
        json!({"term": {"k": {"value": "a", "_name": "named"}}}),
        // Not filled, or not at all.
        json!({"term": {"k": "${missing}"}}),
        json!({"term": {"k": "a${x}"}}),
        json!({"term": {"k": "${x} b"}}),
        json!({"term": {"k": "${x} ${n}"}}),
        json!({"term": {"k": "${x"}}),
        json!({"term": {"k": "${nothing}"}}),
        // No query.
        json!("${clause}"),
        json!({}),
        json!(null),
        json!("a"),
        json!([]),
        json!(3),
        json!({"nope": {}}),
        json!({"term": {"k": "a"}, "terms": {"k": ["b"]}}),
        json!({"term": {"k": "a"}, "boost": 2}),
    ];
    let templates = templates.map(|template| json!({"template": template}));
    let filled = json!({"template": {"term": {"k": "${x}"}}});
    let around = [
        json!({"term": {"k": "${x}"}}),
        json!({"bool": {"filter": [filled], "must_not": {"template": {"term": {"k": "b"}}}}}),
        json!({"constant_score": {"filter": filled}}),
        json!({"function_score": {"query": filled, "functions": [{"filter": filled, "weight": 3}]}}),
        json!({"nested": {"path": "o", "query": {"template": {"term": {"o.k": "${x}"}}}}}),
        json!({"dis_max": {"queries": [filled]}}),
        json!({"boosting": {"positive": {"match_all": {}}, "negative": filled, "negative_boost": 0.5}}),
    ];
    let queries = templates.into_iter().chain(around);
    queries.map(|query| json!({"query": query})).collect()
}

#[tokio::test]
async fn a_pipeline_fills_the_places() {
    let place = Place::new().await;
    let shown = place
        .shown(&format!("?search_pipeline={}", place.0), queries())
        .await;
    place.delete().await;

    assert_snapshot!("filled_templates", shown);
}

#[tokio::test]
async fn without_a_pipeline_the_places_stay() {
    let place = Place::new().await;
    let shown = place.shown("", queries()).await;
    place.delete().await;

    assert_snapshot!("templates_without_a_pipeline", shown);
}

#[tokio::test]
async fn a_template_stands_wherever_a_query_does() {
    let place = Place::new().await;
    let filled = json!({"template": {"term": {"k": "${x}"}}});
    let all = json!({"match_all": {}});
    let of_objects = json!({"template": {"term": {"o.k": "${x}"}}});
    let bodies = [
        json!({"post_filter": filled}),
        json!({"size": 0, "aggs": {"template": {"filter": filled}}}),
        json!({"size": 0, "aggs": {"a": {"filters": {"filters": {"b": filled}}}}}),
        json!({"size": 0, "aggs": {"a": {"filters": {"filters": [filled]}}}}),
        json!({"query": all, "rescore": {"window_size": 5, "query": {"rescore_query": filled}}}),
        json!({"query": all, "highlight": {"fields": {"t": {"highlight_query": {"template": {"match": {"t": "wine"}}}}}}}),
        json!({"query": all, "sort": [{"o.k": {"nested": {"path": "o", "filter": of_objects}}}]}),
    ];
    let mut shown = place
        .shown(&format!("?search_pipeline={}", place.0), bodies)
        .await;

    let query = json!({"template": {"term": {"k": "a"}}});
    let body = json!({"query": query}).to_string();
    for (method, path, body) in [
        ("POST", "_count", body.clone()),
        ("POST", "_validate/query?explain=true", body.clone()),
        ("POST", "_explain/1", body.clone()),
        ("PUT", "_doc/p", json!({"q": query}).to_string()),
        (
            "PUT",
            "_alias/template-queries-alias",
            json!({"filter": query}).to_string(),
        ),
        ("POST", "_delete_by_query?filter_path=total,deleted", body),
    ] {
        let answer = call(method, &format!("/{}/{path}", place.0), Some(&body)).await;
        let answer = line(answer).replace(&place.0, "INDEX");
        writeln!(shown, "{method} {path}\n  {answer}").unwrap();
    }
    place.delete().await;

    assert_snapshot!("templates_in_other_places", shown);
}
