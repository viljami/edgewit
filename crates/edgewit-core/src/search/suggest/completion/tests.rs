//! What a shard completes: `tests/found.jsonl` has suggestions made at random from the texts in `tests/texts.txt`, with what
//! OpenSearch 3.10.1 answered. More are in the compat tests (`suggest/completion.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::super::tests::{Texts, index};

/// An index whose fields read each text of `tests/texts.txt` in other ways. Its weight is one more than the last digit of its line,
/// counted from 0. Each half is a segment.
#[fixture]
fn texts() -> Texts {
    let words = |filter: &str| json!({"type": "custom", "tokenizer": "standard", "filter": ["lowercase", filter]});
    let analysis = json!({
        "filter": {
            "sy": {"type": "synonym_graph", "synonyms": ["ny, new york", "prize => award, price", "a b => ab"]},
            "st": {"type": "stop", "stopwords": ["the", "of", "a"]}
        },
        "analyzer": {
            "st": words("st"), "sy": words("sy"),
            "wd": {
                "type": "custom", "tokenizer": "whitespace", "filter": ["word_delimiter_graph", "lowercase"]
            }
        }
    });
    let mut properties = json!({
        "s": {}, "g": {"analyzer": "st"}, "h": {"analyzer": "st", "preserve_position_increments": false},
        "j": {"analyzer": "standard", "preserve_separators": false}, "y": {"analyzer": "sy"},
        "k": {"analyzer": "keyword", "max_input_length": 7},
        "w": {"analyzer": "wd", "search_analyzer": "standard"}
    });
    let fields = properties.as_object_mut().unwrap();
    for field in fields.values_mut() {
        field["type"] = "completion".into();
    }
    let names: Vec<String> = fields.keys().cloned().collect();
    let texts =
        index(&json!({"settings": {"analysis": analysis}, "mappings": {"properties": properties}}));
    for (id, text) in include_str!("tests/texts.txt").lines().enumerate() {
        let value = json!({"input": text, "weight": id % 10 + 1});
        let doc = names.iter().map(|name| (name.clone(), value.clone()));
        texts.add(&id.to_string(), &Value::Object(doc.collect()));
        if id == 30 {
            texts.refresh();
        }
    }
    texts.refresh();
    texts
}

/// Each option of the suggestion `x` that `body` asks for: its text, document and score.
fn completed(texts: &Texts, body: &str) -> Vec<String> {
    let found = texts.search(body).unwrap().suggest.unwrap();
    let options = found["x"][0]["options"].as_array().unwrap().iter();
    let shown = options.map(|option| {
        let (text, id) = (option["text"].as_str().unwrap(), &option["_id"]);
        format!("{text}: {} {:?}", id.as_str().unwrap(), option["_score"])
    });
    shown
        .map(|shown| shown.replace("Number(", "").replace(')', ""))
        .collect()
}

/// Every other line is a body, and the one after it the options.
#[rstest]
fn a_shard_completes_what_opensearch_completes(texts: Texts) {
    let mut lines = include_str!("tests/found.jsonl").lines();
    while let (Some(body), Some(expected)) = (lines.next(), lines.next()) {
        let expected: Vec<String> = serde_json::from_str(expected).unwrap();
        assert_eq!(completed(&texts, body), expected, "{body}");
    }
}

/// OpenSearch gives fewer options when documents have several texts that match: the others take their places.
#[test]
fn a_document_with_many_texts_takes_one_place() {
    let texts = index(&json!({"mappings": {"properties": {"s": {"type": "completion"}}}}));
    let many: Vec<String> = (0..100)
        .map(|i| format!("aa {}", "b".repeat(i + 1)))
        .collect();
    texts.add("many", &json!({"s": {"input": many, "weight": 9}}));
    texts.add("one", &json!({"s": "ab"}));
    texts.add("two", &json!({"s": ["ab", "ac"]}));
    texts.refresh();
    let body = |more: Value| {
        let mut completion = json!({"field": "s", "size": 3});
        completion
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        json!({"suggest": {"x": {"prefix": "a", "completion": completion}}}).to_string()
    };

    let each = completed(&texts, &body(json!({})));
    let different = completed(&texts, &body(json!({"skip_duplicates": true})));

    assert_eq!(each, ["aa b: many 9.0", "ab: one 1.0", "ab: two 1.0"]);
    assert_eq!(different, ["aa b: many 9.0", "ab: one 1.0", "ac: two 1.0"]);
}
