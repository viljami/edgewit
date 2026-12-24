//! `_termvectors` and `_mtermvectors` as OpenSearch 3.10.1 answers them (ADR 0227): the words of a document or of one that
//! is only in the request, where they stand, how common they are, and the best of them.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/termvector/>

use std::fmt::Write;

use insta::{assert_json_snapshot, assert_snapshot};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    shapes::refusal,
};

async fn create(path: &str, document: &Value) {
    let (status, answer) = call("PUT", path, Some(&document.to_string())).await;
    assert_eq!(status, 201, "{answer}");
}

/// An index with three documents, the last of them not refreshed.
async fn texts() -> String {
    let index = unique_name("terms");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0, "analysis": {
            "normalizer": {"low": {"type": "custom", "filter": ["lowercase"]}},
        }},
        "mappings": {"properties": {
            "title": {"type": "text", "fields": {
                "raw": {"type": "keyword"},
                "en": {"type": "text", "analyzer": "english", "term_vector": "yes"},
            }},
            "all": {"type": "text", "term_vector": "with_positions_offsets"},
            "places": {"type": "text", "term_vector": "with_positions"},
            "offsets": {"type": "text", "term_vector": "with_offsets"},
            "docs": {"type": "text", "index_options": "docs"},
            "plain": {"type": "match_only_text"},
            "tag": {"type": "keyword", "normalizer": "low", "ignore_above": 5, "null_value": "none", "copy_to": "copy"},
            "copy": {"type": "text"},
            "shut": {"type": "text", "index": false},
            "shut_tag": {"type": "keyword", "index": false},
            "named": {"type": "alias", "path": "title"},
            "deep": {"properties": {"text": {"type": "text"}}},
            "nested": {"type": "nested", "properties": {"text": {"type": "text", "term_vector": "yes"}}},
            "empty": {"type": "text"},
            "number": {"type": "integer"},
        }},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    let first = json!({
        "title": "The Running dogs", "all": ["one two", "three  four"], "places": ["one two", "three"], "offsets": "a b a",
        "docs": "one one two", "plain": "b c b", "tag": ["AB", "ab", "TOOLONG", null], "shut": "shut", "shut_tag": "shut", "deep": [{"text": "a b"}, {"text": "c"}], "nested": {"text": "in it"},
        "number": 1,
    });
    let second =
        json!({"title": ["dogs", 1.50, 12, true], "all": "one", "offsets": "a", "deep.text": "a"});
    for (path, document) in [
        ("_doc/1?refresh=true", first),
        ("_doc/2?refresh=true", second),
        ("_doc/3", json!({"title": "not refreshed"})),
    ] {
        create(&format!("/{index}/{path}"), &document).await;
    }
    index
}

/// The words of `answer` as lines: a field with its statistics, then each word with its own.
fn lines(answer: &Value) -> String {
    let shown = |value: &Value| {
        if value.is_null() {
            String::new()
        } else {
            value.to_string()
        }
    };
    let mut out = format!(
        "_id {} _version {} found {}\n",
        answer["_id"], answer["_version"], answer["found"]
    );
    let Some(fields) = answer["term_vectors"].as_object() else {
        return out;
    };
    for (name, field) in fields {
        writeln!(out, "{name} {}", shown(&field["field_statistics"])).unwrap();
        for (word, of_word) in field["terms"].as_object().unwrap() {
            let tokens: Vec<String> = of_word["tokens"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|token| {
                    let [at, start, end] =
                        ["position", "start_offset", "end_offset"].map(|part| shown(&token[part]));
                    format!("{at}:{start}-{end}")
                })
                .collect();
            write!(
                out,
                "  {word}: {} [{}]",
                of_word["term_freq"],
                tokens.join(" ")
            )
            .unwrap();
            for part in ["doc_freq", "ttf", "score"] {
                if !of_word[part].is_null() {
                    write!(out, " {part} {}", of_word[part]).unwrap();
                }
            }
            out.push('\n');
        }
    }
    out
}

/// The answers to `requests` below `/{index}/`, each after the request.
async fn told(index: &str, requests: &[(&str, Value)]) -> String {
    let mut out = String::new();
    for (path, body) in requests {
        let sent = body.to_string();
        let sent = (!body.is_null()).then_some(&*sent);
        let (status, answer) = call("GET", &format!("/{index}/{path}"), sent).await;
        assert_eq!(status, 200, "{path} {body}: {answer}");
        let body = sent.unwrap_or_default();
        writeln!(out, "# {path} {body}\n{}", lines(&answer)).unwrap();
    }
    out
}

#[tokio::test]
async fn the_words_of_a_document() {
    let index = texts().await;

    let path = format!("/{index}/_termvectors/1?fields=docs&term_statistics=true");
    let answer = ok("GET", &path, None).await;
    let missing = ok("GET", &format!("/{index}/_termvectors/nope"), None).await;

    delete_index_quietly(&index).await;
    assert!(answer["took"].is_number());
    assert_json_snapshot!(json!([answer, missing]), {
        "[]._index" => "[index]",
        "[].took" => "[took]",
    });
}

#[tokio::test]
async fn each_field_shows_what_it_keeps() {
    let index = texts().await;
    let shown = told(
        &index,
        &[
            ("_termvectors/1", Value::Null),
            (
                "_termvectors/1?fields=title.raw,title.en,docs,plain&term_statistics=true",
                Value::Null,
            ),
            (
                "_termvectors/1?fields=tag,copy,shut,shut_tag,named,empty,number,nope,nested.text&term_statistics=true",
                Value::Null,
            ),
            ("_termvectors/2?fields=title,deep.*", Value::Null),
            (
                "_termvectors/1?fields=deep.text,%20all&field_statistics=false&offsets=false",
                Value::Null,
            ),
            (
                "_termvectors/1",
                json!({"fields": ["all", "places", "offsets"], "positions": false}),
            ),
            (
                "_termvectors/1?positions=false&offsets=false&fields=all",
                json!({"fieldStatistics": false, "positions": "true"}),
            ),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    assert_snapshot!(shown);
}

#[tokio::test]
async fn a_read_sees_what_no_refresh_has_shown() {
    let index = texts().await;
    let shown = told(
        &index,
        &[
            ("_termvectors/3?fields=title&realtime=false", Value::Null),
            (
                "_termvectors/3?fields=title&term_statistics=true",
                Value::Null,
            ),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    assert_snapshot!(shown);
}

#[tokio::test]
async fn another_analyzer_splits_a_field_again() {
    let index = texts().await;
    let shown = told(
        &index,
        &[
            (
                "_termvectors/1",
                json!({"per_field_analyzer": {"all": "keyword", "title": "keyword"}}),
            ),
            (
                "_termvectors/1",
                json!({"fields": ["title", "tag"], "perFieldAnalyzer": {"title": "english", "tag": "standard"}}),
            ),
            (
                "_termvectors/1",
                json!({"fields": ["title.en"], "per_field_analyzer": {"title.en": "nope"}}),
            ),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    assert_snapshot!(shown);
}

#[tokio::test]
async fn a_document_in_the_request() {
    let index = texts().await;
    let document = json!({
        "title": "Running cats", "tag": ["AB", "TOOLONG", null], "empty": "some words", "shut": "x", "shut_tag": "x",
        "nested": {"text": "q"}, "unknown": "new", "number": 3,
    });
    let shown = told(
        &index,
        &[
            (
                "_termvectors",
                json!({"doc": document, "term_statistics": true}),
            ),
            (
                "_termvectors?fields=title*",
                json!({"doc": {"title": ["a", "b"]}, "per_field_analyzer": {"title": "keyword"}}),
            ),
            (
                "_termvectors",
                json!({"doc": {"empty": "one zebra zebra"}, "filter": {"min_term_freq": 1}}),
            ),
        ],
    )
    .await;
    let known = ok("GET", &format!("/{index}/_mapping"), None).await;
    delete_index_quietly(&index).await;
    assert!(known[&index]["mappings"]["properties"]["unknown"].is_null());
    assert_snapshot!(shown);
}

#[tokio::test]
async fn the_best_words() {
    let index = texts().await;
    let words = "a b c d e f g h i j k l m n o p q r s t u v w x y z aa bb cc bb";
    for id in ["4", "5"] {
        let document = json!({"title": if id == "4" { words } else { "a b c aa" }});
        create(&format!("/{index}/_doc/{id}?refresh=true"), &document).await;
    }
    let title = |filter: Value| json!({"fields": ["title"], "filter": filter, "offsets": false, "positions": false});
    let shown = told(
        &index,
        &[
            ("_termvectors/4", title(json!({}))),
            ("_termvectors/4", title(json!({"max_num_terms": 5}))),
            (
                "_termvectors/4",
                title(json!({"max_num_terms": "2", "min_word_length": 2})),
            ),
            ("_termvectors/4", title(json!({"min_term_freq": 2}))),
            (
                "_termvectors/4",
                title(json!({"max_term_freq": 1, "min_word_length": 2, "max_word_length": 2})),
            ),
            ("_termvectors/4", title(json!({"min_doc_freq": 2}))),
            (
                "_termvectors/4",
                title(json!({"max_doc_freq": 1, "max_num_terms": 3})),
            ),
            ("_termvectors/1", json!({"filter": {"max_num_terms": 1}})),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    assert_snapshot!(shown);
}

#[tokio::test]
async fn several_documents_at_once() {
    let (index, routed) = (texts().await, unique_name("terms-routed"));
    let mapping = json!({"settings": {"number_of_shards": 3}, "mappings": {
        "_routing": {"required": true}, "properties": {"title": {"type": "text"}},
    }});
    ok("PUT", &format!("/{routed}"), Some(&mapping.to_string())).await;
    let path = format!("/{routed}/_doc/1?refresh=true&routing=a");
    create(&path, &json!({"title": "routed"})).await;
    let mut shown = String::new();
    for (path, body) in [
        (
            "_mtermvectors".to_owned(),
            json!({"docs": [
                {"_index": index, "_id": "1", "fields": ["offsets"]},
                {"_index": index, "_id": "nope"},
                {"_index": "no-such-index", "_id": "1"},
                {"_index": routed, "_id": "1"},
                {"_index": routed, "_id": "1", "routing": "a", "fields": ["title"]},
                {"_index": index, "doc": {"places": "x y"}, "term_statistics": true},
            ]}),
        ),
        (
            format!("{index}/_mtermvectors"),
            json!({"ids": ["1", "2", "1"], "parameters": {"fields": ["offsets"], "offsets": false}}),
        ),
        (
            format!(
                "{index}/_mtermvectors?ids=2,1&fields=offsets&offsets=false&term_statistics=true"
            ),
            Value::Null,
        ),
        (
            format!("{index}/_mtermvectors?fields=offsets"),
            json!({"docs": [{"_id": "1"}, {"_id": "1", "fields": ["docs"], "field_statistics": false}]}),
        ),
    ] {
        let sent = body.to_string();
        let sent = (!body.is_null()).then_some(&*sent);
        let answer = ok("GET", &format!("/{path}"), sent).await;
        writeln!(shown, "# {path} {}", sent.unwrap_or_default()).unwrap();
        for item in answer["docs"].as_array().unwrap() {
            if item["error"].is_null() {
                shown.push_str(&lines(item));
            } else {
                writeln!(shown, "_id {} {}", item["_id"], refusal(item)).unwrap();
            }
        }
        shown.push('\n');
    }
    delete_index_quietly(&index).await;
    delete_index_quietly(&routed).await;
    let shown = shown
        .replace(&routed, "[routed]")
        .replace(&index, "[index]");
    assert_snapshot!(shown);
}

#[rstest]
#[case::nothing("_termvectors", json!({}), "action_request_validation_exception: Validation Failed: 1: id or doc is missing;")]
#[case::both("_termvectors/1", json!({"doc": {}}), "parse_exception: failed to parse term vectors request. either [id] or [doc] can be specified, but not both!")]
#[case::unknown("_termvectors/1", json!({"bogus": 1}), "parse_exception: failed to parse term vectors request. unknown field [bogus]")]
#[case::fields("_termvectors/1", json!({"fields": "title"}), "parse_exception: failed to parse term vectors request. field [fields] must be an array")]
#[case::frequencies("_termvectors/1", json!({"dfs": true}), "illegal_argument_exception: distributed frequencies is not supported anymore for term vectors")]
#[case::filter("_termvectors/1", json!({"filter": {"bogus": 1}}), "parse_exception: failed to parse term vectors request. the field [bogus] is not valid for filter parameter for term vector request")]
#[case::version_type("_termvectors/1", json!({"version_type": "bogus"}), "illegal_argument_exception: No version type match [bogus]")]
#[case::flag(
    "_termvectors/1?offsets=x",
    Value::Null,
    "illegal_argument_exception: Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::parameter(
    "_termvectors/1?dfs=true",
    Value::Null,
    "illegal_argument_exception: request [/P/_termvectors/1] contains unrecognized parameter: [dfs]"
)]
#[case::no_documents(
    "_mtermvectors",
    Value::Null,
    "action_request_validation_exception: Validation Failed: 1: multi term vectors: no documents requested;"
)]
#[case::empty("_mtermvectors", json!({"docs": []}), "action_request_validation_exception: Validation Failed: 1: multi term vectors: no documents requested;")]
#[case::no_object("_mtermvectors", json!({"docs": [1]}), "illegal_argument_exception: docs array element should include an object")]
#[case::no_id("_mtermvectors", json!({"ids": [{}]}), "illegal_argument_exception: ids array element should only contain ids")]
#[case::one_id("_mtermvectors", json!({"ids": "1"}), "parse_exception: _mtermvectors: Parameter [ids] not supported")]
#[case::array("_mtermvectors", json!({"x": []}), "parse_exception: no parameter named [x] and type ARRAY")]
#[case::object("_mtermvectors", json!({"x": {}}), "parse_exception: no parameter named [x] and type OBJECT")]
#[case::in_a_document("_mtermvectors", json!({"docs": [{"_id": "1", "bogus": 1}]}), "parse_exception: failed to parse term vectors request. unknown field [bogus]")]
#[case::missing_id("_mtermvectors", json!({"ids": ["1"], "docs": [{"_id": "1"}, {}]}), "action_request_validation_exception: Validation Failed: 1: id or doc is missing;2: at multi term vectors for doc 1;")]
#[tokio::test]
async fn these_are_refused(#[case] path: &str, #[case] body: Value, #[case] expected: &str) {
    let index = unique_name("terms-refused");
    ok("PUT", &format!("/{index}"), None).await;
    let sent = body.to_string();
    let sent = (!body.is_null()).then_some(&*sent);

    let (status, answer) = call("POST", &format!("/{index}/{path}"), sent).await;

    delete_index_quietly(&index).await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(refusal(&answer).replace(&index, "P"), expected);
}

#[tokio::test]
async fn an_index_that_is_missing() {
    let (status, answer) = call("GET", "/no-such-index/_termvectors/1", None).await;
    let (no_index, refused) = call("GET", "/_mtermvectors?ids=1", None).await;

    assert_eq!(status, 404);
    assert_eq!(
        refusal(&answer),
        "index_not_found_exception: no such index [no-such-index]"
    );
    assert_eq!(no_index, 400);
    assert_eq!(
        refusal(&refused),
        "action_request_validation_exception: Validation Failed: 1: index is missing;2: at multi term vectors for doc 0;"
    );
}
