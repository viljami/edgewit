//! The `nested` query: its conditions hold within one object, with the scores and `inner_hits` of the objects that match.
//! <https://docs.opensearch.org/3.10/query-dsl/joining/nested/>

mod functions;
mod inside;
mod patterns;
mod unmatched;
mod words;

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{generated::Random, transcript::Transcript};

/// Orders with `items`, each with `parts` of its own.
fn mapping() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "n": {"type": "long"},
            "t": {"type": "text"},
            "items": {"type": "nested", "properties": {
                "k": {"type": "keyword"},
                "p": {"type": "long"},
                "f": {"type": "boolean"},
                "x": {"type": "text"},
                "o": {"properties": {"k": {"type": "keyword"}}},
                "parts": {"type": "nested", "properties": {
                    "u": {"type": "keyword"}, "v": {"type": "long"}, "w": {"type": "text"},
                }},
            }},
        }},
    })
}

/// The documents `docs`, their ids in order.
pub async fn index(prefix: &str, docs: &[Value]) -> Transcript {
    let mut t = Transcript::create(prefix, &mapping()).await;
    let mut bulk = String::new();
    for (id, doc) in docs.iter().enumerate() {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    t
}

pub async fn orders(prefix: &str) -> Transcript {
    let many: Vec<Value> = (0..100)
        .map(|p| json!({"k": "a", "p": p, "x": vec!["fox"; p % 4 + 1].join(" "), "parts": [{"u": "q", "v": p}]}))
        .collect();
    let docs = [
        json!({"n": 0, "items": [{"k": "a", "p": 1, "x": "quick fox"}, {"k": "b", "p": 5, "x": "lazy dog dog"}]}),
        json!({"n": 1, "t": "fox", "items": [{"k": "a", "p": 5, "x": "fox", "f": true}]}),
        json!({"n": 2, "items": {"k": "a", "p": 1, "o": {"k": "z"}, "f": false}}),
        json!({"n": 3}),
        json!({"n": 4, "items": []}),
        json!({"n": 5, "items": [{}]}),
        json!({"n": 6, "items": [
            {"k": "c", "parts": [{"u": "q", "v": 1, "w": "red bolt"}, {"u": "w", "v": 2}]},
            {"k": "d", "parts": [{"u": "q", "v": 2, "w": "bolt"}]},
        ]}),
        json!({"n": 7, "items": many}),
        json!({"n": 8, "items": [null, {"k": "b", "p": 1}, {"k": ["a", "b"], "p": [5, 6], "parts": {"u": "w", "v": 3}}]}),
    ];
    index(prefix, &docs).await
}

pub fn nested(path: &str, query: Value) -> Value {
    let mut nested = json!({"nested": {"path": path}});
    nested["nested"]["query"] = query;
    nested
}

/// A `nested` query on `path` with more parameters.
fn with(path: &str, query: Value, params: Value) -> Value {
    let mut nested = nested(path, query);
    let Value::Object(params) = params else {
        panic!("parameters are an object");
    };
    for (name, value) in params {
        nested["nested"][name] = value;
    }
    nested
}

/// The hits of `query` in order, with their scores to five decimals, and how many there are.
async fn hits(t: &mut Transcript, query: &Value) -> String {
    let body = json!({"query": query, "size": 200, "_source": false}).to_string();
    let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
    let mut line = answer["hits"]["total"]["value"].to_string();
    for hit in answer["hits"]["hits"].as_array().expect("hits") {
        let (id, score) = (
            hit["_id"].as_str().unwrap(),
            hit["_score"].as_f64().unwrap(),
        );
        write!(line, " {id}:{score:.5}").unwrap();
    }
    line
}

async fn lines(prefix: &str, queries: Vec<Value>) -> Vec<String> {
    let mut t = orders(prefix).await;
    let mut lines = Vec::new();
    for query in queries {
        lines.push(format!("{query} => {}", hits(&mut t, &query).await));
    }
    t.finish().await;
    lines
}

#[tokio::test]
async fn conditions_hold_within_one_object() {
    let both = json!({"bool": {"must": [{"term": {"items.k": "a"}}, {"term": {"items.p": 5}}]}});
    let without = json!({"bool": {"must": [{"term": {"items.k": "a"}}], "must_not": [{"term": {"items.p": 1}}]}});
    let not = json!({"bool": {"must_not": [{"term": {"items.k": "a"}}]}});
    let queries = vec![
        nested("items", both.clone()),
        nested("items", without),
        nested("items", not.clone()),
        json!({"bool": {"must_not": [nested("items", both.clone())]}}),
        json!({"bool": {"must_not": [nested("items", not.clone())]}}),
        json!({"bool": {"filter": [{"range": {"n": {"gte": 1}}}], "must": [nested("items", not)]}}),
        json!({"bool": {"should": [nested("items", both.clone()), {"term": {"n": 3}}]}}),
        json!({"constant_score": {"filter": nested("items", both), "boost": 3}}),
        nested("items", json!({"match_all": {}})),
        nested("items", json!({"exists": {"field": "items"}})),
        nested("items", json!({"exists": {"field": "items.o"}})),
        nested("items", json!({"term": {"items.o.k": "z"}})),
        nested("items", json!({"term": {"n": 1}})),
        nested("items", json!({"match": {"t": "fox"}})),
        nested("items", json!({"ids": {"values": ["1", "3", "5"]}})),
        nested("items", json!({"range": {"items.p": {"gt": 5, "lt": 9}}})),
        nested("items", json!({"terms": {"items.k": ["c", "z"]}})),
        nested("items", json!({"prefix": {"items.k": "b"}})),
        nested("items", json!({"match_phrase": {"items.x": "quick fox"}})),
        nested(
            "items",
            json!({"match": {"items.x": {"query": "fox dog", "operator": "and"}}}),
        ),
        nested(
            "items",
            json!({"query_string": {"query": "items.k:a AND NOT items.p:1"}}),
        ),
        nested("items", json!({"query_string": {"query": "fox"}})),
    ];
    assert_json_snapshot!(lines("nested-one-object", queries).await);
}

#[tokio::test]
async fn score_modes_join_the_scores_of_the_objects() {
    let mut queries = Vec::new();
    for query in [
        json!({"match": {"items.x": "fox"}}),
        json!({"match": {"items.x": {"query": "fox dog", "boost": 2}}}),
        json!({"term": {"items.k": {"value": "a", "boost": 1.5}}}),
        json!({"term": {"items.f": true}}),
        json!({"bool": {"should": [{"term": {"items.k": "a"}}, {"range": {"items.p": {"gte": 2}}}]}}),
    ] {
        queries.push(nested("items", query.clone()));
        for mode in ["avg", "sum", "min", "max", "none"] {
            queries.push(with("items", query.clone(), json!({"score_mode": mode})));
        }
        queries.push(with(
            "items",
            query,
            json!({"score_mode": "sum", "boost": 2.5}),
        ));
    }
    assert_json_snapshot!(lines("nested-score-modes", queries).await);
}

#[tokio::test]
async fn objects_within_objects() {
    let of_q = json!({"bool": {"must": [{"term": {"items.parts.u": "q"}}, {"term": {"items.parts.v": 2}}]}});
    let not_q = json!({"bool": {"must_not": [{"term": {"items.parts.u": "q"}}]}});
    let queries = vec![
        nested("items.parts", of_q.clone()),
        nested("items", nested("items.parts", of_q.clone())),
        nested(
            "items",
            json!({"bool": {"must": [{"term": {"items.k": "c"}}, nested("items.parts", of_q.clone())]}}),
        ),
        nested(
            "items",
            json!({"bool": {"must": [{"term": {"items.k": "d"}}, nested("items.parts", of_q)]}}),
        ),
        nested(
            "items",
            json!({"bool": {"must_not": [nested("items.parts", not_q.clone())]}}),
        ),
        nested("items", nested("items.parts", not_q.clone())),
        nested("items.parts", not_q),
        nested("items", json!({"term": {"items.parts.u": "q"}})),
        nested("items", json!({"exists": {"field": "items.parts"}})),
        nested("items.parts", json!({"term": {"items.k": "c"}})),
        nested("items.parts", json!({"match": {"items.parts.w": "bolt"}})),
        with(
            "items",
            with(
                "items.parts",
                json!({"range": {"items.parts.v": {"gte": 0}}}),
                json!({"score_mode": "sum"}),
            ),
            json!({"score_mode": "sum"}),
        ),
        nested(
            "items",
            with(
                "items.parts",
                json!({"match": {"items.parts.w": "red bolt"}}),
                json!({"score_mode": "max"}),
            ),
        ),
    ];
    assert_json_snapshot!(lines("nested-in-nested", queries).await);
}

/// The answers to `bodies`, their hits' `inner_hits` only.
async fn inner(prefix: &str, bodies: Vec<Value>) -> Vec<Value> {
    let mut t = orders(prefix).await;
    let mut answers = Vec::new();
    for mut body in bodies {
        body["_source"] = false.into();
        let answer = t
            .send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
        let hits: Vec<Value> = answer["hits"]["hits"]
            .as_array()
            .expect("hits")
            .iter()
            .map(|hit| json!({"_id": hit["_id"], "inner_hits": hit["inner_hits"]}))
            .collect();
        answers.push(json!({"query": body["query"], "hits": hits}));
    }
    t.finish().await;
    answers
}

#[tokio::test]
async fn inner_hits_show_the_objects_that_match() {
    let fox = json!({"match": {"items.x": "fox"}});
    let inner_hits = |options: Value| with("items", fox.clone(), json!({"inner_hits": options}));
    let bodies = [
        inner_hits(json!({})),
        inner_hits(json!({"size": 1, "name": "best"})),
        inner_hits(json!({"from": 1, "size": 2})),
        inner_hits(json!({"size": 0})),
        inner_hits(json!({"size": 2, "sort": [{"items.p": "desc"}]})),
        inner_hits(json!({"size": 2, "sort": ["items.k", {"items.p": {"order": "asc"}}]})),
        inner_hits(json!({"size": 1, "_source": false})),
        inner_hits(json!({"size": 1, "_source": ["items.k", "items.o"]})),
        inner_hits(json!({"size": 1, "_source": {"excludes": ["items.x"]}})),
        inner_hits(json!({"size": 1, "_source": "k"})),
        inner_hits(
            json!({"size": 1, "docvalue_fields": ["items.p"], "highlight": {"fields": {"items.x": {}}}}),
        ),
        with(
            "items",
            json!({"bool": {"filter": [{"term": {"items.k": "a"}}]}}),
            json!({"inner_hits": {"size": 1}}),
        ),
        with(
            "items",
            json!({"term": {"items.k": "a"}}),
            json!({"score_mode": "none", "inner_hits": {"size": 1}}),
        ),
        with(
            "items",
            json!({"bool": {"must_not": [{"term": {"items.p": 5}}]}}),
            json!({"inner_hits": {"size": 1}}),
        ),
        json!({"bool": {"should": [
            inner_hits(json!({"size": 1})),
            with("items", json!({"term": {"items.k": "b"}}), json!({"inner_hits": {"name": "b", "size": 1}})),
        ]}}),
        json!({"bool": {"must": [{"term": {"n": 6}}], "must_not": [inner_hits(json!({}))]}}),
    ];
    let bodies = bodies
        .into_iter()
        .map(|query| json!({"query": query}))
        .collect();
    assert_json_snapshot!(inner("nested-inner-hits", bodies).await, { ".**._index" => "[index]" });
}

#[tokio::test]
async fn inner_hits_of_objects_within_objects() {
    let q = json!({"term": {"items.parts.u": "q"}});
    let bodies = vec![
        json!({"query": with("items.parts", q.clone(), json!({"inner_hits": {"size": 2}}))}),
        json!({"query": with(
            "items",
            with("items.parts", q.clone(), json!({"inner_hits": {"size": 1}})),
            json!({"inner_hits": {"size": 2}}),
        )}),
        json!({"query": nested("items", with("items.parts", q.clone(), json!({"inner_hits": {}}))), "size": 1}),
        json!({"query": with("items", nested("items.parts", q), json!({"inner_hits": {"size": 1}}))}),
    ];
    assert_json_snapshot!(inner("nested-inner-hits-deep", bodies).await, { ".**._index" => "[index]" });
}

#[tokio::test]
async fn bad_nested_queries_are_refused() {
    let all = || json!({"match_all": {}});
    let queries = [
        json!({"nested": {}}),
        json!({"nested": "x"}),
        json!({"nested": {"path": "items"}}),
        json!({"nested": {"query": all()}}),
        json!({"nested": {"path": "items", "query": {}}}),
        json!({}),
        with("items", all(), json!({"foo": 1})),
        with("items", all(), json!({"score_mode": "total"})),
        with("items", all(), json!({"score_mode": "AVG"})),
        nested("zz", all()),
        nested("n", all()),
        nested("items.o", all()),
        with("zz", all(), json!({"ignore_unmapped": false})),
        nested("items", nested("zz", all())),
        nested("items", json!({"term": {"items.p": "x"}})),
        with("items", all(), json!({"inner_hits": {"foo": 1}})),
        with("items", all(), json!({"inner_hits": {"size": 101}})),
        with(
            "items",
            all(),
            json!({"inner_hits": {"from": 50, "size": 51, "name": "x"}}),
        ),
        json!({"bool": {"should": [
            with("items", all(), json!({"inner_hits": {}})),
            with("items", all(), json!({"inner_hits": {}})),
        ]}}),
    ];
    let mut t = orders("nested-errors").await;
    let mut errors = Vec::new();
    for query in queries {
        let body = json!({"query": query}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        errors.push(json!({
            "query": query, "error": answer["error"]["root_cause"], "type": answer["error"]["type"],
            "status": answer["status"],
        }));
    }
    let unmapped = with("zz", all(), json!({"ignore_unmapped": true}));
    errors.push(json!({"query": unmapped, "hits": hits(&mut t, &unmapped).await}));
    t.finish().await;
    assert_json_snapshot!(errors, {
        "[].error[].index" => "[index]", "[].error[].index_uuid" => "[index_uuid]",
    });
}

#[tokio::test]
async fn nested_queries_are_counted_explained_and_validated() {
    let query = nested(
        "items",
        json!({"bool": {"must": [{"term": {"items.k": "a"}}, {"match": {"items.x": "fox"}}]}}),
    );
    let body = json!({"query": query}).to_string();
    let mut t = orders("nested-elsewhere").await;
    let count = t.send("POST", "/{index}/_count", Some(&body)).await;
    let valid = t
        .send("POST", "/{index}/_validate/query?explain=true", Some(&body))
        .await;
    let mut explained = Vec::new();
    for id in [1, 3] {
        let path = format!("/{{index}}/_explain/{id}");
        let answer = t.send("POST", &path, Some(&body)).await;
        explained.push(json!([answer["matched"], answer["explanation"]["value"]]));
    }
    t.finish().await;
    assert_eq!(count["count"], 3);
    assert_json_snapshot!(json!([valid["explanations"][0]["explanation"], explained]));
}

pub const KEYS: [&str; 5] = ["a", "b", "c", "d", "e"];

pub fn object(random: &mut Random, deep: bool) -> Value {
    let mut object = json!({});
    if random.chance(85) {
        object["k"] = random.pick(&KEYS).into();
    }
    if random.chance(85) {
        object["p"] = random.below(6).into();
    }
    if random.chance(60) {
        object["x"] = random.sentence(1, 6).into();
    }
    if random.chance(30) {
        object["f"] = random.chance(50).into();
    }
    if deep && random.chance(50) {
        let parts: Vec<Value> = (0..random.below(4))
            .map(|_| json!({"u": random.pick(&KEYS), "v": random.below(6)}))
            .collect();
        object["parts"] = parts.into();
    }
    object
}

fn leaf(random: &mut Random) -> Value {
    match random.below(6) {
        0 | 1 => json!({"term": {"items.k": random.pick(&KEYS)}}),
        2 => json!({"term": {"items.p": random.below(6)}}),
        3 => json!({"range": {"items.p": {"gte": random.below(6)}}}),
        4 => json!({"match": {"items.x": random.sentence(1, 2)}}),
        _ => json!({"exists": {"field": random.pick(&["items.f", "items.x", "items.p"])}}),
    }
}

fn part(random: &mut Random) -> Value {
    let mut query = json!({"bool": {"must": [{"term": {"items.parts.u": random.pick(&KEYS)}}]}});
    let more = json!([{"range": {"items.parts.v": {"lt": random.below(6)}}}]);
    query["bool"][random.pick(&["must_not", "should", "filter"])] = more;
    nested("items.parts", query)
}

/// Clauses on one object, `depth` levels of `bool` deep.
fn conditions(random: &mut Random, depth: usize) -> Value {
    if depth == 0 || random.chance(25) {
        return if random.chance(20) {
            part(random)
        } else {
            leaf(random)
        };
    }
    let mut query = json!({});
    for clause in ["must", "should", "filter", "must_not"] {
        if random.chance(45) {
            let clauses: Vec<Value> = (0..random.between(1, 2))
                .map(|_| conditions(random, depth - 1))
                .collect();
            query[clause] = clauses.into();
        }
    }
    json!({"bool": query})
}

#[tokio::test]
async fn generated_nested_queries_find_the_same_documents() {
    let mut random = Random(0x5eed_0e57);
    let docs: Vec<Value> = (0..200)
        .map(|n| {
            let items: Vec<Value> = (0..random.below(6))
                .map(|_| object(&mut random, true))
                .collect();
            json!({"n": n % 10, "items": items})
        })
        .collect();
    let mut t = index("gen-nested", &docs).await;
    let mut lines = Vec::new();
    for _ in 0..200 {
        let mut query = nested("items", conditions(&mut random, 2));
        if random.chance(60) {
            query["nested"]["score_mode"] =
                random.pick(&["avg", "sum", "min", "max", "none"]).into();
        }
        match random.below(6) {
            0 => query = json!({"bool": {"must_not": [query]}}),
            1 => {
                query =
                    json!({"bool": {"must": [query, {"range": {"n": {"gte": random.below(10)}}}]}});
            }
            2 => query = json!({"bool": {"should": [query, {"term": {"n": random.below(10)}}]}}),
            _ => {}
        }
        lines.push(format!("{query} => {}", hits(&mut t, &query).await));
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}

/// A field of the objects highlights in the document's own hit too.
#[tokio::test]
async fn documents_highlight_the_objects_that_match() {
    let query = nested("items", json!({"match": {"items.x": "quick lazy"}}));
    let body = json!({"query": query, "_source": false, "highlight": {"fields": {"items.x": {}}}});
    let mut t = orders("nested-highlight").await;
    let answer = t
        .send("POST", "/{index}/_search", Some(&body.to_string()))
        .await;
    t.finish().await;
    assert_eq!(
        answer["hits"]["hits"][0]["highlight"],
        json!({"items.x": ["<em>quick</em> fox", "<em>lazy</em> dog dog"]})
    );
}
