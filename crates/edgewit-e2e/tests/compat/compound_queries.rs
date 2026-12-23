//! The queries that combine others: `match_none`, `dis_max`, `boosting` and `function_score`.
//! <https://docs.opensearch.org/3.10/query-dsl/compound/index/>

use std::collections::BTreeMap;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of eight documents, `0` to `7`: `fox` is in the first three `t` of four, `dog` in the second and third,
/// `n` is the number, `k` is `a` for the even ones and `b` for the odd. `f`, `d`, `g`, `m` (several numbers) and
/// `flag` are in all but the last.
async fn index() -> String {
    let index = unique_name("compound-queries");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "t": {"type": "text"}, "n": {"type": "integer"}, "k": {"type": "keyword"}, "f": {"type": "float"},
            "d": {"type": "date"}, "g": {"type": "geo_point"}, "m": {"type": "long"}, "flag": {"type": "boolean"},
        }},
    });
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let mut lines = String::new();
    for n in 0..8_usize {
        let text = ["fox", "fox dog", "quick fox dog", "cat"][n % 4];
        let key = ["a", "b"][n % 2];
        let mut document = json!({"t": text, "n": n, "k": key});
        if n < 7 {
            let float = [0.5, 1.25, 2.1, 3.0, 4.75, 5.5, 60.0][n];
            let lat = [60.0, 60.1, 60.2, 60.3, 60.4, 60.5, 60.6][n];
            document = json!({
                "t": text, "n": n, "k": key, "f": float, "d": format!("2026-01-0{}T12:00:00Z", n + 1),
                "g": {"lat": lat, "lon": 24.0}, "m": [n * 3, 5, n], "flag": n % 3 == 0,
            });
        }
        lines += &json!({"index": {"_id": n.to_string()}}).to_string();
        lines += "\n";
        lines += &document.to_string();
        lines += "\n";
    }
    let path = format!("/{index}/_bulk?refresh=true");
    let (_, answer) = call("POST", &path, Some(&lines)).await;
    assert_eq!(answer["errors"], json!(false), "{answer}");
    index
}

/// `answer` in a line: each hit's `_id` and score, or the status, type and reason of the error and of its root cause.
fn line(index: &str, (status, answer): &(StatusCode, Value)) -> String {
    let error = &answer["error"];
    if error.is_null() {
        let hits = answer["hits"]["hits"].as_array().unwrap();
        let hits = hits
            .iter()
            .map(|hit| format!("{}: {}", hit["_id"].as_str().unwrap(), hit["_score"]));
        let hits: Vec<String> = hits.collect();
        return hits.join(", ");
    }
    let root = &error["root_cause"][0];
    let text = |value: &Value| value.as_str().unwrap_or_default().replace(index, "INDEX");
    format!(
        "{} {} | {}: {}",
        status.as_u16(),
        text(&error["type"]),
        text(&root["type"]),
        text(&root["reason"])
    )
}

/// What each of `queries` finds, by its name.
async fn found(queries: Value) -> BTreeMap<String, String> {
    let index = index().await;
    let mut lines = BTreeMap::new();
    for (name, query) in queries.as_object().unwrap() {
        let body = json!({"query": query}).to_string();
        let answer = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        lines.insert(name.clone(), line(&index, &answer));
    }
    delete_index_quietly(&index).await;
    lines
}

fn fox() -> Value {
    json!({"match": {"t": "fox"}})
}

fn dog() -> Value {
    json!({"match": {"t": "dog"}})
}

fn even() -> Value {
    json!({"term": {"k": "a"}})
}

/// A `function_score` of `fox` with `more` in it.
fn scored(more: Value) -> Value {
    let mut body = json!({"query": fox()});
    let Value::Object(more) = more else {
        panic!("an object")
    };
    body.as_object_mut().unwrap().extend(more);
    json!({"function_score": body})
}

/// Two functions, of which a document has none, one or both.
fn functions() -> Value {
    json!([{"filter": even(), "weight": 2}, {"filter": dog(), "weight": 5}])
}

#[tokio::test]
async fn match_none_finds_nothing() {
    let found = found(json!({
        "alone": {"match_none": {}},
        "with a boost and a name": {"match_none": {"boost": 2, "_name": "none"}},
        "beside another in a should": {"bool": {"should": [{"match_none": {}}, {"term": {"n": 3}}]}},
        "excluded": {"bool": {"must": even(), "must_not": {"match_none": {}}}},
        "required": {"bool": {"must": [even(), {"match_none": {}}]}},
        "bad boost": {"match_none": {"boost": "x"}},
        "unknown parameter": {"match_none": {"x": 1}},
        "a list": {"match_none": []},
    }))
    .await;
    assert_eq!(found["alone"], "");
    insta::assert_json_snapshot!(found);
}

#[tokio::test]
async fn dis_max_scores_the_best_query() {
    let found = found(json!({
        "best": {"dis_max": {"queries": [fox(), dog()]}},
        "tie breaker": {"dis_max": {"queries": [fox(), dog()], "tie_breaker": 0.3}},
        "boost": {"dis_max": {"queries": [fox(), dog()], "tie_breaker": 0.3, "boost": 2.5}},
        "one query": {"dis_max": {"queries": fox()}},
        "one query with a boost": {"dis_max": {"queries": [fox()], "boost": 3}},
        "a keyword": {"dis_max": {"queries": [even(), fox(), dog()], "tie_breaker": 1.0, "_name": "q"}},
        "with match_none": {"dis_max": {"queries": [fox(), {"match_none": {}}], "tie_breaker": 0.5}},
        "in a bool": {"bool": {"must": {"dis_max": {"queries": [fox(), dog()], "boost": 2}}, "should": even()}},
        "a boost that passes a min_score": {"dis_max": {"boost": 9, "queries": [scored(json!({"min_score": 1.5}))]}},
        "as a filter": {"bool": {"filter": {"dis_max": {"queries": [dog(), {"term": {"n": 3}}]}}}},
        "no queries": {"dis_max": {"queries": []}},
        "queries missing": {"dis_max": {}},
        "unknown parameter": {"dis_max": {"queries": [fox()], "x": 1}},
        "bad tie breaker": {"dis_max": {"queries": [fox()], "tie_breaker": "x"}},
        "tie breaker above one": {"dis_max": {"queries": [fox(), dog()], "tie_breaker": 2}},
        "tie breaker below zero": {"dis_max": {"queries": [fox(), dog()], "tie_breaker": -1}},
        "a list": {"dis_max": []},
    }))
    .await;
    insta::assert_json_snapshot!(found);
}

#[tokio::test]
async fn boosting_demotes_what_matches_the_negative_query() {
    let boosting = |boost: Value| json!({"boosting": {"positive": fox(), "negative": dog(), "negative_boost": boost}});
    let found = found(json!({
        "half": boosting(json!(0.5)),
        "nothing left": boosting(json!(0)),
        "above one": boosting(json!(2)),
        "text": boosting(json!("0.3")),
        "boost": {"boosting": {"positive": fox(), "negative": even(), "negative_boost": 0.3, "boost": 3}},
        "a list of one": {"boosting": {"positive": [fox()], "negative": dog(), "negative_boost": 0.5}},
        "in a bool": {"bool": {"must": boosting(json!(0.5)), "should": even(), "boost": 2}},
        "as a filter": {"bool": {"filter": boosting(json!(0.5))}},
        "below zero": boosting(json!(-1)),
        "bad": boosting(json!("x")),
        "no negative_boost": {"boosting": {"positive": fox(), "negative": dog()}},
        "no negative": {"boosting": {"positive": fox(), "negative_boost": 0.5}},
        "no positive": {"boosting": {"negative": dog(), "negative_boost": 0.5}},
        "unknown parameter": {"boosting": {"positive": fox(), "negative": dog(), "negative_boost": 0.5, "x": 1}},
    }))
    .await;
    insta::assert_json_snapshot!(found);
}

#[tokio::test]
async fn function_score_weighs_the_matches() {
    let found = found(json!({
        "nothing": {"function_score": {}},
        "only a query": scored(json!({})),
        "only a weight": {"function_score": {"weight": 3}},
        "weight": scored(json!({"weight": 3})),
        "weight and boost": scored(json!({"weight": 3, "boost": 2})),
        "weight zero": scored(json!({"weight": 0})),
        "empty list": scored(json!({"functions": []})),
        "one filter": scored(json!({"functions": [{"filter": even(), "weight": 2}]})),
        "filter of everything": scored(json!({"score_mode": "avg", "functions": [{"filter": {"match_all": {}}, "weight": 3}]})),
        "average of one with a filter": scored(json!({"score_mode": "avg", "functions": [{"filter": even(), "weight": 3}]})),
        "filter and none": scored(json!({"functions": [{"filter": even(), "weight": 2}, {"weight": 3}]})),
        "max_boost": scored(json!({"weight": 5, "max_boost": 3})),
        "max_boost of a sum": scored(json!({"weight": 5, "max_boost": 3, "boost_mode": "sum"})),
        "min_score": scored(json!({"functions": functions(), "min_score": 0.7})),
        "min_score without functions": scored(json!({"min_score": 0.12})),
        "min_score in a filter": {"bool": {"filter": scored(json!({"functions": functions(), "min_score": 0.7}))}},
        "in a must_not": {"bool": {"must_not": scored(json!({"weight": 2}))}},
        "inside another": {"function_score": {"query": scored(json!({"weight": 3})), "weight": 2, "boost_mode": "sum"}},
        "beside others": {"bool": {"must": scored(json!({"weight": 3})), "should": even(), "boost": 2}},
    }))
    .await;
    insta::assert_json_snapshot!(found);
}

#[tokio::test]
async fn function_score_runs_on_nested_objects() {
    let index = unique_name("compound-queries-nested");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "o": {"type": "nested", "properties": {"n": {"type": "integer"}}},
        }},
    });
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    for n in 0..4 {
        let path = format!("/{index}/_doc/{n}?refresh=true");
        let document = json!({"o": [{"n": n}, {"n": n * 2}]}).to_string();
        call("PUT", &path, Some(&document)).await;
    }
    let body = json!({"query": {"nested": {"path": "o", "score_mode": "max", "query": {"function_score": {
        "query": {"range": {"o.n": {"gte": 2}}}, "field_value_factor": {"field": "o.n", "factor": 1.5},
    }}}}});
    let path = format!("/{index}/_search");
    let answer = call("POST", &path, Some(&body.to_string())).await;
    delete_index_quietly(&index).await;
    assert_eq!(line(&index, &answer), "3: 9.0, 2: 6.0, 1: 3.0");
}

#[rstest]
#[case::multiply("multiply")]
#[case::sum("sum")]
#[case::avg("avg")]
#[case::first("first")]
#[case::max("max")]
#[case::min("min")]
#[tokio::test]
async fn score_mode_joins_the_functions(#[case] mode: &str) {
    let found = found(json!({
        "weights": scored(json!({"functions": functions(), "score_mode": mode})),
        "fields": scored(json!({"score_mode": mode, "functions": [
            {"field_value_factor": {"field": "n"}, "weight": 1.5}, {"filter": even(), "weight": 3},
        ]})),
    }))
    .await;
    insta::with_settings!({snapshot_suffix => mode}, {
        insta::assert_json_snapshot!(found);
    });
}

#[rstest]
#[case::multiply("multiply")]
#[case::replace("replace")]
#[case::sum("sum")]
#[case::avg("avg")]
#[case::max("max")]
#[case::min("min")]
#[tokio::test]
async fn boost_mode_joins_the_query_and_the_functions(#[case] mode: &str) {
    let found = found(json!({
        "weights": scored(json!({"functions": functions(), "boost_mode": mode, "boost": 1.7})),
        "a field": scored(json!({"field_value_factor": {"field": "f"}, "boost_mode": mode})),
    }))
    .await;
    insta::with_settings!({snapshot_suffix => mode}, {
        insta::assert_json_snapshot!(found);
    });
}

#[tokio::test]
async fn field_value_factor_scores_by_a_number() {
    let by = |field: &str, more: Value| {
        let mut factor = json!({"field": field});
        factor
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        json!({"function_score": {"query": {"range": {"n": {"gte": 2}}}, "field_value_factor": factor}})
    };
    let mut queries = json!({
        "float": by("f", json!({"missing": 1})),
        "several numbers": by("m", json!({"missing": 1})),
        "date": by("d", json!({"missing": 1, "modifier": "log"})),
        "boolean": by("flag", json!({"missing": 9})),
        "missing": by("f", json!({"modifier": "ln1p"})),
        "unmapped with a missing": by("zz", json!({"missing": 2})),
        "unmapped": by("zz", json!({})),
        "text": by("t", json!({})),
        "negative": by("n", json!({"factor": -1})),
        "negative of ln": by("n", json!({"factor": 0.1, "modifier": "ln"})),
        "negative of log": by("n", json!({"factor": 0.1, "modifier": "log"})),
        "reciprocal of nothing": {"function_score": {"field_value_factor": {"field": "n", "modifier": "reciprocal"}}},
        "no field": {"function_score": {"field_value_factor": {}}},
        "bad modifier": by("n", json!({"modifier": "x"})),
        "bad factor": by("n", json!({"factor": "x"})),
        "a list of factors": by("n", json!({"factor": [1]})),
        "unknown parameter": by("n", json!({"x": 1})),
    });
    for modifier in [
        "none",
        "log",
        "log1p",
        "log2p",
        "ln",
        "ln1p",
        "ln2p",
        "square",
        "sqrt",
        "reciprocal",
    ] {
        queries[format!("modifier {modifier}")] =
            by("n", json!({"modifier": modifier, "factor": 1.3}));
    }
    insta::assert_json_snapshot!(found(queries).await);
}

#[rstest]
#[case::gauss("gauss")]
#[case::exp("exp")]
#[case::linear("linear")]
#[tokio::test]
async fn decay_scores_by_the_distance_from_an_origin(#[case] shape: &str) {
    let decay = |body: Value| json!({"function_score": {(shape): body}});
    let mut queries = json!({
        "number": decay(json!({"n": {"origin": 3, "scale": 2}})),
        "offset and decay": decay(json!({"n": {"origin": 3, "scale": 2, "offset": 1, "decay": 0.3}})),
        "texts": decay(json!({"n": {"origin": "3", "scale": "2"}})),
        "missing value": decay(json!({"f": {"origin": 3, "scale": 2}})),
        "date": decay(json!({"d": {"origin": "2026-01-03T12:00:00Z", "scale": "2d", "offset": "12h"}})),
        "date math": decay(json!({"d": {"origin": "2026-01-03||+1d", "scale": "36h"}})),
        "place": decay(json!({"g": {"origin": {"lat": 60.2, "lon": 24.0}, "scale": "20km"}})),
        "place with an offset": decay(json!({"g": {"origin": "60.2,24", "scale": "10km", "offset": "5km"}})),
        "no origin": decay(json!({"n": {"scale": 3}})),
        "no scale": decay(json!({"n": {"origin": 3}})),
        "date without a scale": decay(json!({"d": {"origin": "2026-01-03"}})),
        "place without a scale": decay(json!({"g": {"origin": "60.2,24"}})),
        "scale zero": decay(json!({"n": {"origin": 3, "scale": 0}})),
        "decay one": decay(json!({"n": {"origin": 3, "scale": 1, "decay": 1}})),
        "offset below zero": decay(json!({"n": {"origin": 3, "scale": 1, "offset": -1}})),
        "bad scale of a date": decay(json!({"d": {"origin": "2026-01-03", "scale": "2"}})),
        "unknown parameter": decay(json!({"n": {"origin": 3, "scale": 1, "x": 1}})),
        "unmapped": decay(json!({"zz": {"origin": 3, "scale": 1}})),
        "nothing": decay(json!({})),
        "bad mode": decay(json!({"n": {"origin": 3, "scale": 1}, "multi_value_mode": "x"})),
    });
    for mode in ["min", "max", "avg", "sum"] {
        queries[format!("several numbers, {mode}")] =
            decay(json!({"m": {"origin": 6, "scale": 4}, "multi_value_mode": mode}));
    }
    let shown = found(queries).await;
    insta::with_settings!({snapshot_suffix => shape}, {
        insta::assert_json_snapshot!(shown);
    });
}

/// The scores depend on the index's name, so only their range and that they repeat show.
#[rstest]
#[case::by_a_field(json!({"seed": 10, "field": "n"}), true)]
#[case::by_seq_no(json!({"seed": "abc", "field": "_seq_no"}), true)]
#[case::by_id(json!({"seed": 7}), true)]
#[case::by_keyword(json!({"seed": 7, "field": "k"}), true)]
#[case::without_a_seed(json!({}), false)]
#[tokio::test]
async fn random_score_is_from_zero_to_one(#[case] random: Value, #[case] repeats: bool) {
    let index = index().await;
    let body = json!({"query": {"function_score": {"random_score": random}}}).to_string();
    let path = format!("/{index}/_search");
    let (_, first) = call("POST", &path, Some(&body)).await;
    let (_, second) = call("POST", &path, Some(&body)).await;
    delete_index_quietly(&index).await;
    let hits = first["hits"]["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 8, "{first}");
    let scores: Vec<f64> = hits
        .iter()
        .map(|hit| hit["_score"].as_f64().unwrap())
        .collect();
    assert!(
        scores.iter().all(|score| (0.0..1.0).contains(score)),
        "{first}"
    );
    assert!(scores[0] > scores[7], "{first}");
    if repeats {
        assert_eq!(first["hits"], second["hits"]);
    }
}

/// Of several numbers, the first as texts counts: `10` before `9`.
#[tokio::test]
async fn random_score_takes_the_first_of_several_values() {
    let index = unique_name("compound-queries-random");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"m": {"type": "long"}}},
    });
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    for (id, document) in [("0", json!({"m": [9, 10]})), ("1", json!({"m": 10}))] {
        let path = format!("/{index}/_doc/{id}?refresh=true");
        call("PUT", &path, Some(&document.to_string())).await;
    }
    let body = json!({"query": {"function_score": {"random_score": {"seed": 1, "field": "m"}}}});
    let path = format!("/{index}/_search");
    let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
    delete_index_quietly(&index).await;
    let hits = &answer["hits"]["hits"];
    assert_eq!(hits[0]["_score"], hits[1]["_score"], "{answer}");
}

#[tokio::test]
async fn function_score_refuses_what_it_cannot_read() {
    let found = found(json!({
        "weight below zero": scored(json!({"weight": -1})),
        "score mode": scored(json!({"weight": 1, "score_mode": "bogus"})),
        "boost mode": scored(json!({"weight": 1, "boost_mode": "bogus"})),
        "unknown value in a function": scored(json!({"functions": [{"x": 1}]})),
        "unknown function": scored(json!({"functions": [{"x": {}}]})),
        "unknown single function": scored(json!({"x": {}})),
        "no function": scored(json!({"functions": [{"filter": even()}]})),
        "empty function": scored(json!({"functions": [{}]})),
        "a number for a function": scored(json!({"functions": [1]})),
        "functions as an object": scored(json!({"functions": {"weight": 2}})),
        "unknown parameter": scored(json!({"x": 1})),
        "unknown list": scored(json!({"x": []})),
        "weight then functions": scored(json!({"field_value_factor": {"field": "n"}, "functions": [{"weight": 3}]})),
        "functions then weight": scored(json!({"functions": [{"weight": 3}], "weight": 2})),
        "two functions": scored(json!({"field_value_factor": {"field": "n"}, "random_score": {}})),
        "function then weight": scored(json!({"field_value_factor": {"field": "n"}, "weight": 2})),
        "two functions in one": scored(json!({"functions": [{"field_value_factor": {"field": "n"}, "random_score": {}}]})),
        "random with an unknown parameter": scored(json!({"random_score": {"x": 1}})),
        "random with a broken seed": scored(json!({"random_score": {"seed": 2.5}})),
        "random with a list of seeds": scored(json!({"random_score": {"seed": true}})),
        "bad max_boost": scored(json!({"weight": 1, "max_boost": "x"})),
        "a list": {"function_score": []},
    }))
    .await;
    insta::assert_json_snapshot!(found);
}

/// `_explain` shows how the score comes about.
#[rstest]
#[case::match_none("match_none", json!({"match_none": {}}))]
#[case::dis_max("dis_max", json!({"dis_max": {"queries": [fox(), dog()], "tie_breaker": 0.5}}))]
#[case::weight("weight", scored(json!({"weight": 2})))]
#[case::functions("functions", scored(json!({"functions": functions(), "score_mode": "sum", "boost_mode": "avg"})))]
#[case::field_value("field_value", scored(json!({"field_value_factor": {"field": "n", "factor": 2, "modifier": "log1p", "missing": 1}})))]
#[case::decay("decay", scored(json!({"gauss": {"n": {"origin": 3, "scale": 2, "offset": 1}}})))]
#[tokio::test]
async fn explanations_show_the_functions(#[case] name: &str, #[case] query: Value) {
    let index = index().await;
    let body = json!({"query": query}).to_string();
    let (_, explained) = call("POST", &format!("/{index}/_explain/2"), Some(&body)).await;
    delete_index_quietly(&index).await;
    insta::with_settings!({snapshot_suffix => name}, {
        insta::assert_json_snapshot!(explained["explanation"]);
    });
}

/// `_validate/query` shows the queries as Lucene does. It shows the functions of a `function_score` by their addresses.
#[rstest]
#[case::match_none(
    json!({"match_none": {}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#
)]
#[case::dis_max(
    json!({"dis_max": {"queries": [fox(), dog()], "tie_breaker": 0.5, "boost": 2}}), "((t:fox | t:dog)~0.5)^2.0"
)]
#[case::boosting(
    json!({"boosting": {"positive": fox(), "negative": dog(), "negative_boost": 0.5}}),
    "FunctionScoreQuery(t:fox, scored by boost(queryboost(score(t:dog))^0.5))"
)]
#[tokio::test]
async fn validation_shows_the_queries(#[case] query: Value, #[case] shown: &str) {
    let index = index().await;
    let body = json!({"query": query}).to_string();
    let path = format!("/{index}/_validate/query?explain=true");
    let (_, valid) = call("POST", &path, Some(&body)).await;
    delete_index_quietly(&index).await;
    assert_eq!(valid["explanations"][0]["explanation"], shown);
}

/// What a query marks in the hits, and what `_count` counts.
#[tokio::test]
async fn compound_queries_highlight_and_count() {
    let index = index().await;
    let mut shown = BTreeMap::new();
    for (name, query) in [
        (
            "dis_max",
            json!({"dis_max": {"queries": [{"match": {"t": "quick"}}, dog()]}}),
        ),
        (
            "boosting",
            json!({"boosting": {"positive": fox(), "negative": dog(), "negative_boost": 0.5}}),
        ),
        (
            "function_score",
            scored(json!({"functions": functions(), "min_score": 0.7})),
        ),
    ] {
        let body = json!({"query": query, "highlight": {"fields": {"t": {}}}}).to_string();
        let (_, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        let hits = answer["hits"]["hits"].as_array().unwrap();
        let marked: Vec<&Value> = hits.iter().map(|hit| &hit["highlight"]["t"][0]).collect();
        let body = json!({"query": query}).to_string();
        let (_, count) = call("POST", &format!("/{index}/_count"), Some(&body)).await;
        shown.insert(name, json!({"marked": marked, "count": count["count"]}));
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}
