//! Synonyms sets (ADR 0161), which OpenSearch does not have: rules that searches read from the cluster, and that change
//! without closing an index.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

fn open(data: &TempDir) -> TestServer {
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    TestServer::new(edgewit::app(Arc::new(engine)))
}

fn server() -> (TempDir, TestServer) {
    let data = tempfile::tempdir().unwrap();
    let server = open(&data);
    (data, server)
}

async fn send(server: &TestServer, request: &str, body: &Value) -> (StatusCode, Value) {
    let (method, path) = request.split_once(' ').unwrap();
    let request = server.method(Method::from_bytes(method.as_bytes()).unwrap(), path);
    let answer = match body {
        Value::Null => request.await,
        body => request.json(body).await,
    };
    (answer.status_code(), answer.json())
}

async fn ok(server: &TestServer, request: &str, body: &Value) -> Value {
    let (status, answer) = send(server, request, body).await;
    assert!(status.is_success(), "{request}: {answer}");
    answer
}

fn set(rules: &[(&str, &str)]) -> Value {
    let rules: Vec<Value> = rules
        .iter()
        .map(|(id, synonyms)| json!({"id": id, "synonyms": synonyms}))
        .collect();
    json!({ "synonyms_set": rules })
}

/// An index whose searches read the set `set`, after a filter that leaves out `the`.
fn index(set: &str) -> Value {
    json!({
        "settings": {"analysis": {
            "filter": {
                "words": {"type": "synonym_graph", "synonyms_set": set},
                "the": {"type": "stop", "stopwords": ["the"]},
            },
            "analyzer": {"find": {"tokenizer": "standard", "filter": ["lowercase", "the", "words"]}},
        }},
        "mappings": {"properties": {"t": {"type": "text", "search_analyzer": "find"}}},
    })
}

/// The index `products`, which reads the set `shop`, with a notebook and a television.
async fn products(server: &TestServer) {
    ok(
        server,
        "PUT /_synonyms/shop",
        &set(&[("tv", "tv, television")]),
    )
    .await;
    ok(server, "PUT /products", &index("shop")).await;
    for (id, text) in [("1", "a notebook"), ("2", "a television")] {
        let request = format!("PUT /products/_doc/{id}?refresh=true");
        ok(server, &request, &json!({"t": text})).await;
    }
}

/// The ids of the products that a search for `words` finds.
async fn find(server: &TestServer, words: &str) -> Vec<String> {
    let query = json!({"query": {"match": {"t": words}}});
    let found = ok(server, "POST /products/_search", &query).await;
    let hits = found["hits"]["hits"].as_array().unwrap().iter();
    hits.map(|hit| hit["_id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_change_of_a_set_shows_in_the_next_search() {
    let (_data, server) = server();
    products(&server).await;
    assert_eq!(find(&server, "tv").await, ["2"]);
    assert_eq!(find(&server, "laptop").await, [""; 0]);

    let rules = set(&[("pc", "laptop, notebook")]);
    let answer = ok(&server, "PUT /_synonyms/shop", &rules).await;

    assert_eq!(
        answer,
        json!({"result": "updated", "reloaded_indices": ["products"]})
    );
    assert_eq!(find(&server, "laptop").await, ["1"]);
    assert_eq!(find(&server, "tv").await, [""; 0]);
}

#[tokio::test]
async fn rules_change_one_by_one() {
    let (_data, server) = server();
    products(&server).await;
    let written = |result: &str| json!({"result": result, "reloaded_indices": ["products"]});

    let rule = json!({"synonyms": " laptop => notebook "});
    let answer = ok(&server, "PUT /_synonyms/shop/pc", &rule).await;
    assert_eq!(answer, written("created"));
    assert_eq!(find(&server, "laptop").await, ["1"]);
    assert_eq!(
        ok(&server, "GET /_synonyms/shop", &Value::Null).await,
        json!({"count": 2, "synonyms_set": [
            {"id": "tv", "synonyms": "tv, television"},
            {"id": "pc", "synonyms": "laptop => notebook"},
        ]})
    );

    let rule = json!({"synonyms": "telly, television"});
    let answer = ok(&server, "PUT /_synonyms/shop/tv", &rule).await;
    assert_eq!(answer, written("updated"));
    assert_eq!(find(&server, "telly").await, ["2"]);
    assert_eq!(find(&server, "tv").await, [""; 0]);
    assert_eq!(
        ok(&server, "GET /_synonyms/shop/tv", &Value::Null).await,
        json!({"id": "tv", "synonyms": "telly, television"})
    );

    let answer = ok(&server, "DELETE /_synonyms/shop/tv", &Value::Null).await;
    assert_eq!(answer, written("deleted"));
    assert_eq!(find(&server, "telly").await, [""; 0]);
}

#[tokio::test]
async fn a_set_survives_a_restart() {
    let (data, before) = server();
    products(&before).await;
    drop(before);

    let server = open(&data);

    assert_eq!(find(&server, "tv").await, ["2"]);
    ok(
        &server,
        "PUT /_synonyms/shop",
        &set(&[("a", "tele, television")]),
    )
    .await;
    assert_eq!(find(&server, "tele").await, ["2"]);
}

#[tokio::test]
async fn sets_are_listed_by_name_in_pages() {
    let (_data, server) = server();
    let created = ok(&server, "PUT /_synonyms/b", &set(&[])).await;
    assert_eq!(
        created,
        json!({"result": "created", "reloaded_indices": []})
    );
    let rules = set(&[("1", "a, b"), ("2", "c, d"), ("3", "e, f")]);
    ok(&server, "PUT /_synonyms/a", &rules).await;

    let (first, second) = (
        json!({"synonyms_set": "a", "count": 3}),
        json!({"synonyms_set": "b", "count": 0}),
    );
    for (request, shown) in [
        ("GET /_synonyms", json!([first, second])),
        ("GET /_synonyms?size=1", json!([first])),
        ("GET /_synonyms?from=1", json!([second])),
    ] {
        let answer = ok(&server, request, &Value::Null).await;
        assert_eq!(answer, json!({"count": 2, "results": shown}), "{request}");
    }
    let answer = ok(&server, "GET /_synonyms/a?from=1&size=1", &Value::Null).await;
    assert_eq!(
        answer,
        json!({"count": 3, "synonyms_set": [{"id": "2", "synonyms": "c, d"}]})
    );
}

#[tokio::test]
async fn a_rule_without_an_id_gets_one() {
    let (_data, server) = server();
    let rules = json!({"synonyms_set": [{"synonyms": "a, b"}, {"synonyms": "c, d"}]});

    ok(&server, "PUT /_synonyms/s", &rules).await;

    let answer = ok(&server, "GET /_synonyms/s", &Value::Null).await;
    let id = |at: usize| answer["synonyms_set"][at]["id"].as_str().unwrap();
    assert_ne!(id(0), id(1));
    let rule = ok(
        &server,
        &format!("GET /_synonyms/s/{}", id(1)),
        &Value::Null,
    )
    .await;
    assert_eq!(rule["synonyms"], "c, d");
}

/// A set stays while an index has it, and an index gets only a set that exists.
#[tokio::test]
async fn a_set_in_use_is_not_deleted() {
    let (_data, server) = server();
    products(&server).await;

    let (status, answer) = send(&server, "DELETE /_synonyms/shop", &Value::Null).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["reason"],
        "the synonyms set [shop] cannot be deleted while these indices use it: [products]"
    );
    assert_eq!(find(&server, "tv").await, ["2"]);
    ok(&server, "DELETE /products", &Value::Null).await;
    let answer = ok(&server, "DELETE /_synonyms/shop", &Value::Null).await;
    assert_eq!(answer, json!({"acknowledged": true}));
    let (status, answer) = send(&server, "PUT /products", &index("shop")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["reason"],
        "the synonyms set [shop] does not exist: create it first with PUT /_synonyms/shop"
    );
}

/// `the` is no word for the index, so nothing can stand for it.
#[tokio::test]
async fn rules_that_an_index_cannot_use_change_nothing() {
    let (_data, server) = server();
    products(&server).await;

    let rules = set(&[("the", "the, a")]);
    let (status, answer) = send(&server, "PUT /_synonyms/shop", &rules).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["type"], "illegal_argument_exception");
    assert_eq!(
        answer["error"]["reason"],
        "the index [products] cannot use these rules of the synonyms set [shop]: Failed to build analyzers: [find]"
    );
    let rule = ok(&server, "GET /_synonyms/shop/tv", &Value::Null).await;
    assert_eq!(rule["synonyms"], "tv, television");
    assert_eq!(find(&server, "tv").await, ["2"]);
}

#[rstest]
#[case::no_json("PUT /_synonyms/s", json!("x"), 400, "request body must be a JSON object")]
#[case::no_list("PUT /_synonyms/s", json!({}), 400, "[synonyms_set] must be a list of rules, such as {\"id\": \"tv\", \"synonyms\": \"tv, television\"}")]
#[case::another_key("PUT /_synonyms/s", json!({"synonyms_set": [], "x": 1}), 400, "unknown key [x] beside [synonyms_set]")]
#[case::a_text_for_a_rule("PUT /_synonyms/s", json!({"synonyms_set": ["a, b"]}), 400, "a rule of [synonyms_set] must be an object with [synonyms]")]
#[case::a_number_for_an_id("PUT /_synonyms/s", json!({"synonyms_set": [{"id": 1, "synonyms": "a, b"}]}), 400, "[id] of a rule must be a string")]
#[case::no_synonyms("PUT /_synonyms/s/r", json!({}), 400, "[synonyms] of the rule [r] must be a string, such as \"tv, television\"")]
#[case::another_key_of_a_rule("PUT /_synonyms/s/r", json!({"synonyms": "a, b", "id": "r"}), 400, "unknown key [id] beside [synonyms]")]
#[case::a_rule_that_is_none("PUT /_synonyms/s/r", json!({"synonyms": "a => b => c"}), 400, "[a => b => c] of the rule [r] is no synonym rule: it has more than one [=>]")]
#[case::a_rule_of_no_set("PUT /_synonyms/none/r", json!({"synonyms": "a, b"}), 404, "synonyms set [none] not found")]
#[case::no_set(
    "GET /_synonyms/none",
    Value::Null,
    404,
    "synonyms set [none] not found"
)]
#[case::no_set_to_delete(
    "DELETE /_synonyms/none",
    Value::Null,
    404,
    "synonyms set [none] not found"
)]
#[case::no_rule(
    "GET /_synonyms/s/none",
    Value::Null,
    404,
    "synonym rule [none] not found in the synonyms set [s]"
)]
#[case::no_rule_to_delete(
    "DELETE /_synonyms/s/none",
    Value::Null,
    404,
    "synonym rule [none] not found in the synonyms set [s]"
)]
#[case::a_page_below_0(
    "GET /_synonyms?from=-1",
    Value::Null,
    400,
    "[from] must be a number from 0 up, got [-1]"
)]
#[case::another_parameter(
    "GET /_synonyms/s/r?size=1",
    Value::Null,
    400,
    "request [/_synonyms/s/r] contains unrecognized parameter: [size]"
)]
#[tokio::test]
async fn what_is_refused(
    #[case] request: &str,
    #[case] body: Value,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let (_data, server) = server();
    ok(&server, "PUT /_synonyms/s", &set(&[("r", "x, y")])).await;

    let (answered, answer) = send(&server, request, &body).await;

    assert_eq!(answer["error"]["reason"], reason);
    assert_eq!(answered.as_u16(), status);
}

/// `_analyze` with the analyzer of an index reads the set; a filter in the request itself cannot name one.
#[tokio::test]
async fn analyze_shows_the_rules_of_an_index() {
    let (_data, server) = server();
    products(&server).await;

    let request = json!({"analyzer": "find", "text": "tv"});
    let answer = ok(&server, "POST /products/_analyze", &request).await;
    let filter = json!({"type": "synonym", "synonyms_set": "shop"});
    let request = json!({"tokenizer": "standard", "filter": [filter], "text": "tv"});
    let (status, refused) = send(&server, "POST /products/_analyze", &request).await;

    let tokens = answer["tokens"].as_array().unwrap().iter();
    let mut tokens: Vec<&str> = tokens
        .map(|token| token["token"].as_str().unwrap())
        .collect();
    tokens.sort_unstable();
    assert_eq!(tokens, ["television", "tv"]);
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refused["error"]["reason"],
        "[synonyms_set] here is not supported by Edgewit: only a filter in the settings of an index can name a synonyms set"
    );
}
