//! What finds the words of fields that are indexed in other ways, and how it scores.

use super::{
    Map, StatusCode, TEXTS, Value, assert_json_snapshot, call, delete_index_quietly, index_of,
    json, ok, put, reasons, rstest,
};

/// A `text` field for each way to index it.
fn fields(kind: &str) -> Map<String, Value> {
    let ways = json!({
        "docs": {"index_options": "docs"},
        "freqs": {"index_options": "freqs"},
        "any_length": {"norms": false},
        "docs_any_length": {"index_options": "docs", "norms": false},
        "constant": {"similarity": "boolean"},
        "boosted": {"boost": 2},
        "constant_boosted": {"similarity": "boolean", "boost": 3},
        "pairs": {"index_phrases": true},
        "starts": {"index_prefixes": {}},
        "short_starts": {"index_prefixes": {"min_chars": 1, "max_chars": 2}, "index_options": "docs"},
        "pairs_constant": {"index_phrases": true, "similarity": "boolean"},
        "pairs_any_length": {"index_phrases": true, "norms": false, "boost": 2},
        "vectors": {"term_vector": "with_positions_offsets"},
    });
    let mut fields = ways.as_object().unwrap().clone();
    for field in fields.values_mut() {
        field["type"] = kind.into();
    }
    fields
}

/// The score of each document that `body` finds in `index`, or why it is refused.
async fn found(index: &str, query: &Value) -> Value {
    let body = json!({"query": query, "size": 20}).to_string();
    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
    if status != StatusCode::OK {
        return reasons(&answer, index);
    }
    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let scores = hits.map(|hit| {
        (
            hit["_id"].as_str().unwrap().to_owned(),
            hit["_score"].clone(),
        )
    });
    Value::Object(scores.collect())
}

#[rstest]
#[case::term("term", |f: &str| json!({"term": {f: {"value": "fox", "boost": 1.5}}}))]
#[case::words("words", |f: &str| json!({"match": {f: "quick fox"}}))]
#[case::all_words("all_words", |f: &str| json!({"match": {f: {"query": "quick fox", "operator": "and"}}}))]
#[case::one_word_twice("one_word_twice", |f: &str| json!({"match": {f: "fox fox"}}))]
#[case::phrase("phrase", |f: &str| json!({"match_phrase": {f: "quick fox"}}))]
#[case::longer_phrase("longer_phrase", |f: &str| json!({"match_phrase": {f: {"query": "the quick fox", "boost": 2}}}))]
#[case::loose_phrase("loose_phrase", |f: &str| json!({"match_phrase": {f: {"query": "quick fox", "slop": 2}}}))]
#[case::phrase_of_one("phrase_of_one", |f: &str| json!({"match_phrase": {f: "fox"}}))]
#[case::start_of_a_phrase("start_of_a_phrase", |f: &str| json!({"match_phrase_prefix": {f: "brown do"}}))]
#[case::start_of_a_word("start_of_a_word", |f: &str| json!({"match_phrase_prefix": {f: "do"}}))]
#[case::start_with_a_limit("start_with_a_limit", |f: &str| json!({"match_phrase_prefix": {f: {"query": "do", "max_expansions": 1}}}))]
#[case::long_start("long_start", |f: &str| json!({"match_phrase_prefix": {f: "dog dogs d"}}))]
#[case::prefix("prefix", |f: &str| json!({"prefix": {f: "do"}}))]
#[case::words_and_a_start("words_and_a_start", |f: &str| json!({"match_bool_prefix": {f: "quick fo"}}))]
#[case::fuzzy("fuzzy", |f: &str| json!({"fuzzy": {f: "fxo"}}))]
#[case::terms("terms", |f: &str| json!({"terms": {f: ["fox", "dog"]}}))]
#[case::exists("exists", |f: &str| json!({"exists": {"field": f}}))]
#[case::query_string("query_string", |f: &str| json!({"query_string": {"query": "\"brown dog\" fo*", "fields": [f]}}))]
#[case::other_field("other_field", |f: &str| json!({"multi_match": {"query": "quick fox", "type": "cross_fields", "fields": [f, "plain"]}}))]
#[tokio::test]
async fn text(#[case] name: &str, #[case] query: fn(&str) -> Value) {
    let ways = fields("text");
    let mut all = ways.clone();
    all.insert("plain".to_owned(), json!({"type": "text"}));
    let index = index_of("word-scores", &all, &TEXTS.map(Value::from)).await;
    let mut seen = Map::new();
    for field in ways.keys() {
        seen.insert(field.clone(), found(&index, &query(field)).await);
    }
    delete_index_quietly(&index).await;
    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("text", seen);
    });
}

/// The parts of a score.
#[tokio::test]
async fn explained() {
    let index = index_of("word-scores", &fields("text"), &TEXTS.map(Value::from)).await;
    let mut seen = Map::new();
    for field in ["docs", "any_length", "constant_boosted", "pairs", "boosted"] {
        for text in ["fox", "quick fox"] {
            if field == "docs" && text != "fox" {
                continue;
            }
            let body = json!({"query": {"match_phrase": {field: text}}}).to_string();
            let answer = ok("POST", &format!("/{index}/_explain/5"), Some(&body)).await;
            seen.insert(format!("{field} {text}"), answer["explanation"].clone());
        }
    }
    delete_index_quietly(&index).await;
    assert_json_snapshot!(seen);
}

/// How a query on each field is shown.
#[tokio::test]
async fn described() {
    let index = index_of("word-scores", &fields("text"), &[]).await;
    let mut seen = Map::new();
    for field in ["boosted", "pairs", "pairs_any_length"] {
        for query in [
            json!({"term": {field: "fox"}}),
            json!({"match": {field: {"query": "quick fox", "boost": 2}}}),
            json!({"match_phrase": {field: "the quick fox"}}),
            json!({"match_phrase": {field: {"query": "quick fox", "slop": 1}}}),
        ] {
            let body = json!({ "query": query }).to_string();
            let path = format!("/{index}/_validate/query?explain=true");
            let answer = ok("POST", &path, Some(&body)).await;
            let shown = answer["explanations"][0]["explanation"].clone();
            seen.insert(query.to_string(), shown);
        }
    }
    delete_index_quietly(&index).await;
    assert_json_snapshot!(seen);
}

/// The boost of a field is that of a query for a whole value.
#[tokio::test]
async fn boosted_values() {
    let mut fields = Map::new();
    for kind in ["keyword", "date", "boolean", "match_only_text"] {
        fields.insert(kind.to_owned(), json!({"type": kind, "boost": 2}));
    }
    fields.insert(
        "constant".to_owned(),
        json!({"type": "keyword", "similarity": "boolean"}),
    );
    let index = index_of("boosted-values", &fields, &[]).await;
    for (id, day, flag) in [
        ("0", "2020-01-01", json!(true)),
        ("1", "2021-01-01", json!([true, false])),
    ] {
        let source = json!({"keyword": "fox", "constant": "fox", "match_only_text": "fox", "date": day, "boolean": flag});
        put(&index, id, &source).await;
    }
    let mut seen = Map::new();
    for query in [
        json!({"term": {"keyword": "fox"}}),
        json!({"match": {"keyword": {"query": "fox", "boost": 3}}}),
        json!({"terms": {"keyword": ["fox"]}}),
        json!({"prefix": {"keyword": "f"}}),
        json!({"fuzzy": {"constant": "fix"}}),
        json!({"term": {"date": "2020-01-01"}}),
        json!({"range": {"date": {"lte": "2020-01-01"}}}),
        json!({"term": {"boolean": true}}),
        json!({"terms": {"boolean": [true]}}),
        json!({"terms": {"boolean": [true, "true"]}}),
        json!({"terms": {"boolean": [true, false]}}),
        json!({"range": {"boolean": {"gt": false, "boost": 3}}}),
        json!({"range": {"boolean": {"gte": false}}}),
        json!({"match": {"match_only_text": "fox"}}),
    ] {
        seen.insert(query.to_string(), found(&index, &query).await);
    }
    delete_index_quietly(&index).await;
    assert_json_snapshot!(seen);
}
