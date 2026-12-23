//! What a shard completes: `tests/found.jsonl` has suggestions made at random from the texts in `tests/texts.txt`, with what
//! OpenSearch 3.10.1 answered. `tests/found_in_contexts.jsonl` has those of `tests/in_contexts.jsonl`. More are in the compat tests (`suggest/completion.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::super::tests::{Texts, index};

/// An index with the fields `names`, which read a text in other ways: each has the `contexts`, if any. Two more fields
/// are for contexts of the document.
fn read_in_ways(names: &[&str], contexts: &Value) -> Texts {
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
    let ways = json!({
        "s": {}, "g": {"analyzer": "st"}, "h": {"analyzer": "st", "preserve_position_increments": false},
        "j": {"analyzer": "standard", "preserve_separators": false}, "y": {"analyzer": "sy"},
        "k": {"analyzer": "keyword", "max_input_length": 7},
        "w": {"analyzer": "wd", "search_analyzer": "standard"}
    });
    let mut properties = json!({"cat": {"type": "keyword"}, "loc": {"type": "geo_point"}});
    for name in names {
        let mut field = ways[*name].clone();
        field["type"] = "completion".into();
        if !contexts.is_null() {
            field["contexts"] = contexts.clone();
        }
        properties[*name] = field;
    }
    index(&json!({"settings": {"analysis": analysis}, "mappings": {"properties": properties}}))
}

/// The lines of `tests/texts.txt`. The weight of each is one more than the last digit of its line, counted from 0. Each
/// half is a segment.
#[fixture]
fn texts() -> Texts {
    let names = ["s", "g", "h", "j", "y", "k", "w"];
    let texts = read_in_ways(&names, &Value::Null);
    for (id, text) in include_str!("tests/texts.txt").lines().enumerate() {
        let value = json!({"input": text, "weight": id % 10 + 1});
        add(&texts, id, &names, &value, json!({}));
    }
    texts.refresh();
    texts
}

/// The documents of `tests/in_contexts.jsonl`.
#[fixture]
fn in_contexts() -> Texts {
    let names = ["s", "g", "h", "j", "k"];
    let contexts = json!([
        {"name": "c", "type": "category"}, {"name": "g", "type": "geo", "precision": 4},
        {"name": "p", "type": "category", "path": "cat"},
        {"name": "q", "type": "geo", "path": "loc", "precision": 3}
    ]);
    let texts = read_in_ways(&names, &contexts);
    for (id, line) in include_str!("tests/in_contexts.jsonl").lines().enumerate() {
        let mut doc: Value = serde_json::from_str(line).unwrap();
        let value = doc["seek"].take();
        add(&texts, id, &names, &value, doc);
    }
    texts.refresh();
    texts
}

/// Adds the document number `id` with `value` in each of the fields `names`.
fn add(texts: &Texts, id: usize, names: &[&str], value: &Value, mut doc: Value) {
    for name in names {
        doc[*name] = value.clone();
    }
    texts.add(&id.to_string(), &doc);
    if id == 30 {
        texts.refresh();
    }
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

/// Every other line of `cases` is a body, and the one after it the options.
#[rstest]
#[case::texts(texts(), include_str!("tests/found.jsonl"))]
#[case::in_contexts(in_contexts(), include_str!("tests/found_in_contexts.jsonl"))]
fn a_shard_completes_what_opensearch_completes(#[case] texts: Texts, #[case] cases: &str) {
    let mut lines = cases.lines();
    while let (Some(body), Some(expected)) = (lines.next(), lines.next()) {
        let expected: Vec<String> = serde_json::from_str(expected).unwrap();
        assert_eq!(completed(&texts, body), expected, "{body}");
    }
}

/// OpenSearch shows some of the contexts when it stops early. With `skip_duplicates` it shows the best one of a text.
#[rstest]
#[case::each(false, json!({"c": ["a", "ab"], "p": ["b"]}))]
#[case::of_each_text(true, json!({"c": ["ab"]}))]
fn an_option_shows_the_contexts_that_were_asked_for(#[case] skip: bool, #[case] expected: Value) {
    let contexts = json!([
        {"name": "c", "type": "category"}, {"name": "p", "type": "category", "path": "cat"}
    ]);
    let texts = read_in_ways(&["s"], &contexts);
    let value = json!({"input": "abc", "contexts": {"c": ["a", "ab", "c"]}});
    texts.add("1", &json!({"s": value, "cat": ["b", "z"]}));
    texts.refresh();
    let wanted = json!({
        "c": [{"context": "a", "prefix": true}, {"context": "ab", "boost": 3}], "p": ["b", "none"]
    });
    let completion = json!({"field": "s", "contexts": wanted, "skip_duplicates": skip});
    let body = json!({"suggest": {"x": {"prefix": "ab", "completion": completion}}});

    let found = texts.search(&body.to_string()).unwrap().suggest.unwrap();

    let option = &found["x"][0]["options"][0];
    assert_eq!(option["contexts"], expected);
    assert_eq!(option["_score"], 3.0);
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
