//! The mapping of a `completion` field, the values it takes, and what other searches find in it.

use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use super::{add, index, starting, suggested};
use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// The type, reason and first cause of an error.
fn error(status: StatusCode, answer: &Value) -> Value {
    let error = &answer["error"];
    if error.is_null() {
        return json!(status.as_u16());
    }
    let cause = &error["caused_by"];
    json!([
        status.as_u16(),
        error["type"],
        error["reason"],
        cause["type"],
        cause["reason"]
    ])
}

#[tokio::test]
async fn parameters_of_the_field() {
    let mut all = Map::new();
    for (name, params) in [
        ("none", json!({})),
        (
            "all",
            json!({
                "analyzer": "standard", "search_analyzer": "keyword", "preserve_separators": false,
                "preserve_position_increments": "false", "max_input_length": "20",
            }),
        ),
        ("an old name", json!({"max_input_len": 7})),
        (
            "the same search analyzer",
            json!({"search_analyzer": "simple"}),
        ),
        ("an analyzer that is not there", json!({"analyzer": "nope"})),
        ("no length", json!({"max_input_length": 0})),
        ("a length of letters", json!({"max_input_length": "x"})),
        ("separators of letters", json!({"preserve_separators": "x"})),
        ("index", json!({"index": false})),
        ("doc values", json!({"doc_values": true})),
        ("unknown", json!({"foo": 1})),
    ] {
        let mut field = json!({"type": "completion"});
        for (param, value) in params.as_object().unwrap() {
            field[param] = value.clone();
        }
        let index = unique_name("completed");
        let created = put_index(
            &index,
            Some(&json!({"mappings": {"properties": {"s": field}}})),
        )
        .await;
        let status = created.status();
        let answer: Value = created.json().await.unwrap();
        let mut shown = json!([
            status.as_u16(),
            answer["error"]["type"],
            answer["error"]["reason"]
        ]);
        if status == StatusCode::OK {
            let (_, answer) = call("GET", &format!("/{index}/_mapping"), None).await;
            shown = answer[&index]["mappings"]["properties"]["s"].clone();
            delete_index_quietly(&index).await;
        }
        all.insert(name.to_owned(), shown);
    }
    insta::assert_json_snapshot!(all);
}

#[tokio::test]
async fn changes_of_the_mapping() {
    let index = index(
        1,
        json!({"s": {"type": "completion"}, "t": {"type": "text"}}),
        &[],
    )
    .await;
    let mut all = Vec::new();
    for field in [
        json!({"s": {"type": "completion", "max_input_length": 9}}),
        json!({"s": {"type": "completion", "search_analyzer": "standard"}}),
        json!({"s": {"type": "completion"}}),
        json!({"s": {"type": "completion", "analyzer": "standard", "preserve_separators": false}}),
        json!({"s": {"type": "text"}}),
        json!({"t": {"type": "text", "fields": {"s": {"type": "completion"}}}}),
    ] {
        let path = format!("/{index}/_mapping");
        let body = json!({"properties": field}).to_string();
        let (status, answer) = call("PUT", &path, Some(&body)).await;
        let (_, mapping) = call("GET", &path, None).await;
        all.push(json!([
            error(status, &answer),
            mapping[&index]["mappings"]["properties"]
        ]));
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(all);
}

#[tokio::test]
async fn values_of_the_field() {
    let index = index(
        1,
        json!({"s": {"type": "completion", "max_input_length": 6}}),
        &[],
    )
    .await;
    let mut all = Map::new();
    for (name, value) in [
        ("null", json!(null)),
        ("an empty list", json!([])),
        ("null in a list", json!([null])),
        ("a list in a list", json!([["na"]])),
        ("a number", json!(5)),
        ("a number in a list", json!(["na", 5])),
        ("a boolean", json!(true)),
        ("no input", json!({"weight": 3})),
        ("an empty object", json!({})),
        ("no inputs", json!({"input": []})),
        ("null input", json!({"input": null})),
        ("a number input", json!({"input": 5})),
        ("numbers in the input", json!({"input": [5]})),
        ("weight below 0", json!({"input": "na", "weight": -1})),
        (
            "weight too large",
            json!({"input": "na", "weight": 2_147_483_648_i64}),
        ),
        ("largest weight", json!({"input": "nb", "weight": i32::MAX})),
        ("a fraction", json!({"input": "na", "weight": 1.5})),
        ("a weight as text", json!({"input": "nc", "weight": "4"})),
        ("a weight of letters", json!({"input": "na", "weight": "x"})),
        ("null weight", json!({"input": "na", "weight": null})),
        ("unknown", json!({"input": "na", "foo": 1})),
        ("contexts", json!({"input": "na", "contexts": {}})),
        ("a control character", json!("n\u{1f}a")),
        ("another", json!("n\u{1e}a")),
        ("a zero", json!("n\u{0}a")),
        ("blank", json!(["  ", "nd"])),
        ("empty", json!("")),
        ("longer than the longest", json!("nelongest")),
        ("cut in a letter", json!("nfabc\u{1d4b3}\u{1d4b4}")),
        (
            "the same twice",
            json!(["ng", {"input": ["ng", "ng"], "weight": 5}, {"input": "ng", "weight": 2}]),
        ),
    ] {
        let (status, answer) = add(&index, name, &json!({"s": value})).await;
        all.insert(name.to_owned(), error(status, &answer));
    }
    all.insert(
        "found".into(),
        suggested(&index, vec![("s", starting("n", &json!({})))]).await,
    );
    let body = json!({"query": {"exists": {"field": "_ignored"}}, "sort": ["_doc"], "size": 20});
    let (_, answer) = call(
        "POST",
        &format!("/{index}/_search"),
        Some(&body.to_string()),
    )
    .await;
    let ignored = answer["hits"]["hits"].as_array().unwrap().iter();
    all.insert(
        "ignored".into(),
        ignored
            .map(|hit| json!([hit["_id"], hit["_ignored"]]))
            .collect(),
    );
    let body = json!({"query": {"exists": {"field": "s"}}, "size": 30});
    let (_, answer) = call(
        "POST",
        &format!("/{index}/_search"),
        Some(&body.to_string()),
    )
    .await;
    let mut there: Vec<String> = answer["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["_id"].to_string())
        .collect();
    there.sort_unstable();
    all.insert("there".into(), json!(there));
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(all);
}

#[tokio::test]
async fn other_searches_of_the_field() {
    let docs = [
        json!({"s": "Nobel Prize"}),
        json!({"s": ["noble", "novel"]}),
        json!({"n": 1}),
    ];
    let index = index(1, json!({"s": {"type": "completion"}}), &docs).await;
    let mut all = Map::new();
    for (name, body) in [
        ("term", json!({"query": {"term": {"s": "nobel prize"}}})),
        ("terms", json!({"query": {"terms": {"s": ["noble"]}}})),
        (
            "a range without bounds",
            json!({"query": {"range": {"s": {}}}}),
        ),
        ("exists", json!({"query": {"exists": {"field": "s"}}})),
        ("prefix", json!({"query": {"prefix": {"s": "nob"}}})),
        ("wildcard", json!({"query": {"wildcard": {"s": "nob*"}}})),
        ("regexp", json!({"query": {"regexp": {"s": "nob.*"}}})),
        ("fuzzy", json!({"query": {"fuzzy": {"s": "nibel"}}})),
        ("range", json!({"query": {"range": {"s": {"gt": "a"}}}})),
        (
            "start of a phrase",
            json!({"query": {"match_phrase_prefix": {"s": "nob"}}}),
        ),
        (
            "start of a word",
            json!({"query": {"match_bool_prefix": {"s": "nob"}}}),
        ),
        ("sort", json!({"sort": ["s"]})),
        (
            "terms aggregation",
            json!({"aggs": {"a": {"terms": {"field": "s"}}}}),
        ),
        ("doc values", json!({"docvalue_fields": ["s"]})),
        ("collapse", json!({"collapse": {"field": "s"}})),
        ("fields", json!({"fields": ["s"], "_source": false})),
        (
            "words of every field",
            json!({"query": {"query_string": {"query": "zzz"}}}),
        ),
    ] {
        let (status, answer) = call(
            "POST",
            &format!("/{index}/_search"),
            Some(&body.to_string()),
        )
        .await;
        let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
        let hits = hits
            .map(|hit| json!([hit["_id"], hit["_score"], hit["fields"]]))
            .collect();
        let shown = if status == StatusCode::OK {
            hits
        } else {
            crate::suggest::shown(status, &answer)
        };
        all.insert(name.to_owned(), shown);
    }
    let (_, caps) = call("GET", &format!("/{index}/_field_caps?fields=s"), None).await;
    all.insert("capabilities".into(), caps["fields"]["s"].clone());
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(all);
}

/// Edgewit gives each of them the same score.
#[tokio::test]
async fn a_match_finds_whole_texts() {
    let docs = [
        json!({"s": "Nobel Prize"}),
        json!({"s": ["noble", "novel-prize"]}),
        json!({"s": "nobel prize winner"}),
    ];
    let index = index(1, json!({"s": {"type": "completion"}}), &docs).await;
    let mut all = Map::new();
    for (name, query) in [
        ("match", json!({"match": {"s": "nobel PRIZE"}})),
        ("a word of it", json!({"match": {"s": "nobel"}})),
        (
            "match_phrase",
            json!({"match_phrase": {"s": "novel prize"}}),
        ),
        ("every field", json!({"multi_match": {"query": "Noble"}})),
        (
            "query_string",
            json!({"query_string": {"query": "s:\"nobel prize\""}}),
        ),
        (
            "another analyzer",
            json!({"match": {"s": {"query": "nobel prize", "analyzer": "standard"}}}),
        ),
        (
            "another analyzer, one word",
            json!({"match": {"s": {"query": "noble", "analyzer": "keyword"}}}),
        ),
        ("a term", json!({"term": {"s": "nobel\u{1f}prize"}})),
        ("no words", json!({"match": {"s": "42"}})),
    ] {
        let body = json!({"query": query}).to_string();
        let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let hits = answer["hits"]["hits"].as_array().unwrap().iter();
        all.insert(
            name.to_owned(),
            hits.map(|hit| hit["_id"].clone()).collect(),
        );
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(all);
}
