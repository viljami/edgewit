//! `rescore`, and what each hit says of the queries that found it: `matched_queries` and `_explanation`.
//! <https://docs.opensearch.org/3.10/query-dsl/rescore/>

use std::fmt::Write;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

const WORDS: [&str; 6] = ["fox", "dog", "cat", "bird", "cow", "hen"];

/// Two shards with 30 documents of up to five words `t`, a number `n` and a keyword `k`.
async fn index() -> String {
    let index = unique_name("rescored");
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {
            "t": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "integer"},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let mut bulk = String::new();
    for i in 0..30 {
        let text: Vec<&str> = (1..3 + i % 4).map(|j| WORDS[(i * j + j) % 6]).collect();
        let doc = json!({"t": text.join(" "), "n": i, "k": WORDS[i % 3]});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{i}\"}}}}\n{doc}").unwrap();
    }
    let path = format!("/{index}/_bulk?refresh=true");
    let (status, answer) = call("POST", &path, Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    index
}

/// The number `n` as a score.
fn by_n() -> Value {
    json!({"function_score": {
        "field_value_factor": {"field": "n", "missing": 1}, "boost_mode": "replace",
    }})
}

/// A rescorer of `query` with the `options`, for the best `window` hits.
fn rescorer(query: &Value, window: &Value, options: &Value) -> Value {
    let mut inner = json!({"rescore_query": query});
    for (name, value) in options.as_object().into_iter().flatten() {
        inner[name] = value.clone();
    }
    json!({"window_size": window, "query": inner})
}

/// What a search answers: its total, best score and hits, or its error.
async fn answer(path: &str, body: &Value) -> Value {
    let (status, answer) = call("POST", path, Some(&body.to_string())).await;
    let root = &answer["error"]["root_cause"][0];
    if !root.is_null() {
        let (kind, reason) = (&root["type"], &root["reason"]);
        return json!([status.as_u16(), kind, reason]);
    }
    let hits = answer["hits"]["hits"].as_array().unwrap();
    let mut shown = json!({
        "total": answer["hits"]["total"]["value"],
        "max_score": answer["hits"]["max_score"],
        "hits": hits.iter().map(|hit| json!([hit["_id"], hit["_score"]])).collect::<Vec<_>>(),
    });
    if let Some(best) = answer["aggregations"]["best"]["hits"]["hits"][0].as_object() {
        shown["best"] = json!([best["_id"], best["_score"]]);
    }
    shown
}

/// The answers to `requests`, each a `rescore` and what else the body has.
async fn answers(requests: Vec<(&str, Value, Value)>) -> Value {
    let index = index().await;
    let mut shown = Map::new();
    for (name, rescore, rest) in requests {
        let mut body = json!({"query": {"match": {"t": "fox dog"}}, "rescore": rescore});
        for (key, value) in rest.as_object().into_iter().flatten() {
            body[key] = value.clone();
        }
        let answer = answer(&format!("/{index}/_search"), &body).await;
        shown.insert(name.to_owned(), answer);
    }
    delete_index_quietly(&index).await;
    Value::Object(shown)
}

#[tokio::test]
async fn the_best_hits_are_scored_again() {
    let none = || json!({});
    let n = |window: i64, options: Value| rescorer(&by_n(), &json!(window), &options);
    let cat = json!({"match": {"t": "cat"}});
    let near = json!({"match_phrase": {"t": {"query": "fox cat", "slop": 2}}});
    let weights = json!({"query_weight": 0.7, "rescore_query_weight": "1.2"});
    let two = json!([
        rescorer(&cat, &json!(20), &none()),
        n(3, json!({"score_mode": "multiply"})),
    ]);
    let best = json!({"best": {"top_hits": {"size": 1}}});
    let by_n_first =
        json!({"best": {"top_hits": {"size": 1, "sort": [{"n": "asc"}], "track_scores": true}}});
    let shown = answers(vec![
        ("a window", n(5, none()), none()),
        (
            "ten without a window",
            json!({"query": {"rescore_query": by_n()}}),
            none(),
        ),
        ("weights", n(5, weights), none()),
        (
            "avg",
            n(8, json!({"score_mode": "avg", "query_weight": 2})),
            none(),
        ),
        (
            "max",
            n(8, json!({"score_mode": "MAX", "query_weight": 2})),
            none(),
        ),
        (
            "min",
            n(8, json!({"score_mode": "min", "query_weight": 2})),
            none(),
        ),
        (
            "total",
            n(8, json!({"score_mode": "total", "query_weight": 2})),
            none(),
        ),
        (
            "multiply",
            n(8, json!({"score_mode": "multiply", "query_weight": 2})),
            none(),
        ),
        ("one after the other", two, none()),
        ("some match", rescorer(&near, &json!(50), &none()), none()),
        ("no window", n(0, json!({"query_weight": 2})), none()),
        (
            "a text as window",
            rescorer(&by_n(), &json!("5"), &none()),
            none(),
        ),
        (
            "a fraction as window",
            rescorer(&by_n(), &json!(1.5), &none()),
            none(),
        ),
        ("an empty list", json!([]), none()),
        ("a window above the page", n(20, none()), json!({"size": 1})),
        (
            "a second page",
            n(20, none()),
            json!({"from": 4, "size": 3}),
        ),
        ("no hits", n(20, none()), json!({"size": 0})),
        ("sorted by score", n(5, none()), json!({"sort": ["_score"]})),
        (
            "post_filter",
            n(5, none()),
            json!({"post_filter": {"term": {"k": "fox"}}}),
        ),
        ("min_score", n(5, none()), json!({"min_score": 0.5})),
        ("top_hits", n(5, none()), json!({"size": 1, "aggs": best})),
        (
            "sorted top_hits",
            n(5, none()),
            json!({"size": 1, "aggs": by_n_first}),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn what_cannot_be_scored_again() {
    let none = || json!({});
    let n = |options: Value| rescorer(&by_n(), &json!(5), &options);
    let window = |window: Value| rescorer(&by_n(), &window, &none());
    let of = |query: Value| json!({"query": query});
    let shown = answers(vec![
        ("a window too large", window(json!(10_001)), none()),
        ("a word as window", window(json!("many")), none()),
        ("a sort", n(none()), json!({"sort": ["n"]})),
        (
            "the worst first",
            n(none()),
            json!({"sort": [{"_score": "asc"}]}),
        ),
        ("collapse", n(none()), json!({"collapse": {"field": "k"}})),
        ("nothing", none(), none()),
        ("a text", json!("x"), none()),
        ("null", Value::Null, none()),
        ("a window alone", json!({"window_size": 3}), none()),
        ("another rescorer", json!({"learned": {}}), none()),
        ("an unknown value", json!({"size": 1}), none()),
        ("a list as query", of(json!([])), none()),
        ("a text as query", of(json!("x")), none()),
        ("no rescore_query", of(none()), none()),
        (
            "a text as rescore_query",
            of(json!({"rescore_query": "x"})),
            none(),
        ),
        (
            "an unknown query",
            of(json!({"rescore_query": {"nope": {}}})),
            none(),
        ),
        ("an unknown option", n(json!({"boost": 1})), none()),
        (
            "an unknown score_mode",
            n(json!({"score_mode": "sum"})),
            none(),
        ),
        (
            "a number as score_mode",
            n(json!({"score_mode": 3})),
            none(),
        ),
        (
            "a word as weight",
            n(json!({"query_weight": "heavy"})),
            none(),
        ),
        (
            "a malformed query",
            rescorer(&json!({"range": {"n": {"gte": "x"}}}), &json!(5), &none()),
            none(),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

/// A scroll shows its hits in one order, which `rescore` would change with every page.
#[tokio::test]
async fn a_scroll_is_not_scored_again() {
    let index = index().await;
    let body = json!({"size": 0, "rescore": rescorer(&by_n(), &json!(5), &json!({}))});

    let shown = answer(&format!("/{index}/_search?scroll=1m"), &body).await;

    delete_index_quietly(&index).await;
    assert_eq!(
        shown,
        json!([
            400,
            "action_request_validation_exception",
            "Validation Failed: 1: [size] cannot be [0] in a scroll context;2: using [rescore] is not allowed in a \
             scroll context;"
        ])
    );
}

/// The hits of `body` with what they say of the queries.
async fn said(index: &str, url: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search{url}");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let hits = answer["hits"]["hits"].as_array().unwrap();
    hits.iter()
        .map(|hit| json!([hit["_id"], hit["matched_queries"]]))
        .collect()
}

#[tokio::test]
async fn hits_name_the_queries_that_match_them() {
    let index = index().await;
    let named = |field: &str, value: Value, name: &str| json!({"term": {field: {"value": value, "_name": name}}});
    let either = json!({"bool": {
        "should": [named("k", json!("fox"), "first"), named("k", json!("dog"), "second")],
        "must_not": [named("n", json!(0), "never")],
        "filter": [{"range": {"n": {"lte": 4, "_name": "third"}}}],
        "_name": "all",
    }});
    let twice = json!({"bool": {"should": [named("n", json!(1), "x"), named("n", json!(2), "x")]}});
    let score = json!({"match": {"t": {"query": "hen", "_name": "score"}}});
    let sort = json!(["n"]);
    let mut shown = Map::new();
    for (name, url, body) in [
        ("clauses", "", json!({"query": either, "sort": sort})),
        ("one name twice", "", json!({"query": twice, "sort": sort})),
        (
            "with scores",
            "?include_named_queries_score=true",
            json!({"query": score, "size": 2}),
        ),
        (
            "post_filter and rescore",
            "",
            json!({
                "size": 3,
                "post_filter": {"range": {"n": {"gt": 20, "_name": "after"}}},
                "rescore": rescorer(&named("k", json!("dog"), "again"), &json!(9), &json!({})),
            }),
        ),
        (
            "a filter aggregation",
            "",
            json!({"size": 1, "aggs": {"f": {"filter": named("k", json!("fox"), "f")}}}),
        ),
    ] {
        shown.insert(name.to_owned(), said(&index, url, &body).await);
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}

/// Every query takes a `_name`.
#[rstest]
#[case::match_all(json!({"match_all": {"_name": "q"}}))]
#[case::terms(json!({"terms": {"k": ["fox"], "_name": "q"}}))]
#[case::exists(json!({"exists": {"field": "n", "_name": "q"}}))]
#[case::ids(json!({"ids": {"values": ["3"], "_name": "q"}}))]
#[case::match_phrase(json!({"match_phrase": {"t": {"query": "fox", "_name": "q"}}}))]
#[case::multi_match(json!({"multi_match": {"query": "fox", "fields": ["t"], "_name": "q"}}))]
#[case::query_string(json!({"query_string": {"query": "t:fox", "_name": "q"}}))]
#[case::prefix(json!({"prefix": {"k": {"value": "f", "_name": "q"}}}))]
#[case::fuzzy(json!({"fuzzy": {"t": {"value": "fax", "_name": "q"}}}))]
#[case::constant_score(json!({"constant_score": {"filter": {"match_all": {}}, "_name": "q"}}))]
#[case::dis_max(json!({"dis_max": {"queries": [{"match_all": {}}], "_name": "q"}}))]
#[case::function_score(json!({"function_score": {"weight": 2, "_name": "q"}}))]
#[case::a_number(json!({"term": {"n": {"value": 3, "_name": 7}}}))]
#[tokio::test]
async fn every_query_takes_a_name(#[case] query: Value) {
    let index = index().await;

    let shown = said(&index, "", &json!({"query": query, "size": 1})).await;

    delete_index_quietly(&index).await;
    let name = if query.to_string().contains('7') {
        "7"
    } else {
        "q"
    };
    assert_eq!(shown[0][1], json!([name]));
}

/// An object found by `inner_hits` names the queries inside `nested` that match it; its document does not.
#[tokio::test]
async fn objects_name_the_queries_that_match_them() {
    let index = unique_name("named_objects");
    let body = json!({"mappings": {"properties": {
        "o": {"type": "nested", "properties": {"x": {"type": "integer"}}},
    }}});
    put_index(&index, Some(&body)).await;
    let doc = json!({"o": [{"x": 1}, {"x": 2}]}).to_string();
    call("PUT", &format!("/{index}/_doc/1?refresh=true"), Some(&doc)).await;
    let query = json!({"nested": {"path": "o", "_name": "outside", "inner_hits": {}, "query": {"bool": {
        "should": [{"range": {"o.x": {"gt": 1, "_name": "inside"}}}, {"match_all": {}}],
    }}}});

    let search = json!({"query": query}).to_string();
    let (_, answer) = call("POST", &format!("/{index}/_search"), Some(&search)).await;

    delete_index_quietly(&index).await;
    let hit = &answer["hits"]["hits"][0];
    assert_eq!(hit["matched_queries"], json!(["outside"]), "{answer}");
    let objects = &hit["inner_hits"]["o"]["hits"]["hits"];
    assert_eq!(objects[0]["matched_queries"], json!(["inside"]), "{answer}");
    assert_eq!(objects[1]["matched_queries"], Value::Null, "{answer}");
}

/// The value and the description of each level of `explanation`, without the numbers Lucene gives documents.
pub fn levels(explanation: &Value) -> Value {
    let details = explanation["details"].as_array().unwrap();
    let text = explanation["description"].as_str().unwrap();
    let text = match (text.find(" in "), text.find(") [")) {
        (Some(start), Some(end)) if start < end => format!("{}{}", &text[..start], &text[end..]),
        _ => text.to_owned(),
    };
    json!({
        "description": text,
        "value": explanation["value"],
        "details": details.iter().map(levels).collect::<Vec<_>>(),
    })
}

#[tokio::test]
async fn hits_explain_their_score() {
    let index = index().await;
    let mut shown = Map::new();
    let fox = json!({"term": {"k": "fox"}});
    let twice = json!([
        rescorer(
            &fox,
            &json!(2),
            &json!({"query_weight": 2, "score_mode": "avg"})
        ),
        rescorer(&by_n(), &json!(1), &json!({"rescore_query_weight": 3})),
    ]);
    for (name, url, body) in [
        (
            "in the body",
            "",
            json!({"explain": true, "size": 1, "query": {"match": {"t": "cow"}}}),
        ),
        (
            "in the URL",
            "?explain=true",
            json!({"size": 1, "sort": ["n"], "query": fox}),
        ),
        (
            "the URL wins",
            "?explain=false",
            json!({"explain": true, "size": 1}),
        ),
        (
            "rescored",
            "",
            json!({"explain": true, "size": 4, "query": {"terms": {"k": ["cat", "fox"]}}, "rescore": twice}),
        ),
    ] {
        let path = format!("/{index}/_search{url}");
        let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
        let hits = answer["hits"]["hits"].as_array().unwrap();
        let hits: Vec<Value> = hits
            .iter()
            .map(|hit| {
                if hit["_explanation"].is_null() {
                    return Value::Null;
                }
                assert!(hit["_node"].is_string(), "{hit}");
                let shard = hit["_shard"].as_str().unwrap();
                let shard = shard.replace(&index, "index");
                json!([
                    hit["_id"],
                    shard,
                    hit["_score"],
                    levels(&hit["_explanation"])
                ])
            })
            .collect();
        shown.insert(name.to_owned(), hits.into());
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}
