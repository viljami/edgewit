//! `highlight` on the words of a phrase, marked where they stand together, and with `require_field_match: false`, where
//! a field is searched for what the query looks for in another.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/highlight/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// The `highlight` of a document with the `fields`, for `query`, which need not match it.
async fn marked(fields: &Value, query: &Value, highlight: &Value) -> Value {
    let index = unique_name("highlight-phrase");
    let body = json!({"mappings": {"properties": {
        "t": {"type": "text"},
        "other": {"type": "text"},
        "e": {"type": "text", "analyzer": "english"},
        "tr": {"type": "text", "analyzer": "turkish"},
        "k": {"type": "keyword"},
    }}});
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let path = format!("/{index}/_doc/1?refresh=true");
    let (status, answer) = call("PUT", &path, Some(&fields.to_string())).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let query = json!({"bool": {"must": [{"match_all": {}}], "should": [query]}});
    let body = json!({"query": query, "highlight": highlight}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;
    let none = || Value::Object(Map::new());
    let hit = &answer["hits"]["hits"][0];
    hit.get("highlight").cloned().unwrap_or_else(none)
}

fn phrase(text: &str, slop: u32) -> Value {
    json!({"match_phrase": {"t": {"query": text, "slop": slop}}})
}

#[rstest]
#[case::together(
    "new york is new, not york",
    phrase("new york", 0),
    "<em>new</em> <em>york</em> is new, not york"
)]
#[case::repeated(
    "new new york york",
    phrase("new york", 0),
    "new <em>new</em> <em>york</em> york"
)]
#[case::overlapping(
    "a b a b a c a",
    phrase("a b a", 0),
    "<em>a</em> <em>b</em> <em>a</em> <em>b</em> <em>a</em> c a"
)]
#[case::one_word("new york new", phrase("new", 0), "<em>new</em> york <em>new</em>")]
#[case::near(
    "new big york, york",
    phrase("new york", 1),
    "<em>new</em> big <em>york</em>, york"
)]
#[case::turned_around(
    "york new york and york",
    phrase("new york", 2),
    "<em>york</em> <em>new</em> <em>york</em> and york"
)]
#[case::last_word_started(
    "new yorker york",
    json!({"match_phrase_prefix": {"t": "new yo"}}),
    "<em>new</em> <em>yorker</em> york"
)]
#[case::last_word_started_near(
    "run c runs b runs",
    json!({"match_phrase_prefix": {"t": {"query": "run ru", "slop": 1}}}),
    "<em>run</em> c runs b runs"
)]
#[case::quoted(
    "new york new",
    json!({"query_string": {"query": "\"new york\""}}),
    "<em>new</em> <em>york</em> new"
)]
#[case::quoted_near(
    "york, new. york",
    json!({"query_string": {"query": "t:\"york new\"~1"}}),
    "<em>york</em>, <em>new</em>. <em>york</em>"
)]
#[case::simple(
    "new york new",
    json!({"simple_query_string": {"query": "\"new york\"", "fields": ["t", "k"]}}),
    "<em>new</em> <em>york</em> new"
)]
#[case::on_several_fields(
    "new york new",
    json!({"multi_match": {"query": "new york", "fields": ["t", "k"], "type": "phrase"}}),
    "<em>new</em> <em>york</em> new"
)]
#[case::beside_a_word(
    "new york, york new",
    json!({"query_string": {"query": "t:\"new york\" OR t:york"}}),
    "<em>new</em> <em>york</em>, <em>york</em> new"
)]
#[tokio::test]
async fn words_are_marked_inside_the_phrase(
    #[case] text: &str,
    #[case] query: Value,
    #[case] expected: &str,
) {
    let highlight = json!({"fields": {"*": {}}});
    let marked = marked(&json!({"t": text}), &query, &highlight).await;
    assert_eq!(marked, json!({"t": [expected]}));
}

#[rstest]
#[case::apart("york new", 0)]
#[case::too_far("new very big york", 1)]
#[tokio::test]
async fn words_outside_a_phrase_are_not_marked(#[case] text: &str, #[case] slop: u32) {
    let highlight = json!({"fields": {"*": {}}});
    let marked = marked(&json!({"t": text}), &phrase("new york", slop), &highlight).await;
    assert_eq!(marked, json!({}));
}

/// A phrase does not go from one value of a `text` field to the next, whose words are 100 places away.
#[rstest]
#[case::exact(0, json!({"t": ["<em>new</em> <em>york</em>"]}))]
#[case::a_value_away(100, json!({"t": ["<em>new</em> <em>york</em>", "<em>new</em>", "<em>york</em>"]}))]
#[tokio::test]
async fn values_are_apart(#[case] slop: u32, #[case] expected: Value) {
    let fields = json!({"t": ["new york", "new", "york"]});
    let highlight = json!({"fields": {"*": {}}});
    let marked = marked(&fields, &phrase("new york", slop), &highlight).await;
    assert_eq!(marked, expected);
}

/// The stop words of the phrase leave a gap, and the words are found by their stems.
#[tokio::test]
async fn a_stemmed_phrase_marks_the_words_as_written() {
    let fields = json!({"e": "Running with the dogs, a dog runs"});
    let query = json!({"match_phrase": {"e": "runs with the dog"}});
    let marked = marked(&fields, &query, &json!({"fields": {"*": {}}})).await;
    let expected = "<em>Running</em> with the <em>dogs</em>, a dog runs";
    assert_eq!(marked, json!({"e": [expected]}));
}

/// A capital `I` in a pattern is the Turkish one.
#[tokio::test]
async fn a_pattern_is_read_in_the_language_of_its_field() {
    let fields = json!({"tr": "Isparta güzel"});
    let query = json!({"query_string": {"query": "tr:Isp*"}});
    let marked = marked(&fields, &query, &json!({"fields": {"*": {}}})).await;
    assert_eq!(marked, json!({"tr": ["<em>Isparta</em> güzel"]}));
}

#[rstest]
#[case::words_in_a_keyword(
    json!({"match": {"t": "New York"}}),
    json!({"t": ["<em>New</em> <em>York</em>"], "other": ["in <em>new</em> <em>york</em>"], "k": ["<em>new</em>"]})
)]
#[case::keyword_in_words(
    json!({"match": {"k": "new york"}}),
    json!({"k": ["<em>new york</em>"]})
)]
#[case::phrase(
    phrase("in new", 0),
    json!({"other": ["<em>in</em> <em>new</em> york"]})
)]
#[case::stems(
    json!({"match": {"e": "news"}}),
    json!({"t": ["<em>New</em> York"], "other": ["in <em>new</em> york"], "k": ["<em>new</em>"]})
)]
#[case::pattern(
    json!({"prefix": {"t": "yo"}}),
    json!({"t": ["New <em>York</em>"], "other": ["in new <em>york</em>"]})
)]
#[case::unmapped_field(json!({"match": {"nope": "new"}}), json!({}))]
#[tokio::test]
async fn other_fields_are_searched_for_what_the_query_looks_for(
    #[case] query: Value,
    #[case] expected: Value,
) {
    let fields = json!({"t": "New York", "other": "in new york", "k": ["new", "new york"]});
    let highlight = json!({"require_field_match": false, "fields": {"*": {}}});
    assert_eq!(marked(&fields, &query, &highlight).await, expected);
}
