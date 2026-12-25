//! `delimited_payload`, `delimited_term_freq` and `type_as_payload`: what they put with a word, where it is shown, how it
//! counts, and the texts that they cannot read.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, unique_name},
};

/// An index with a field for each of the filters.
async fn index() -> String {
    let index = unique_name("payloads");
    let words = |filter: &str| json!({"tokenizer": "whitespace", "filter": [filter]});
    let payloads = "with_positions_offsets_payloads";
    let body = json!({
        "settings": {"number_of_shards": 1, "analysis": {
            "filter": {
                "whole": {"type": "delimited_payload", "encoding": "int"},
                "text": {"type": "delimited_payload", "encoding": "identity", "delimiter": "/"},
            },
            "analyzer": {
                "number": words("delimited_payload"), "whole": words("whole"), "text": words("text"),
                "kind": {"tokenizer": "standard", "filter": ["type_as_payload"]},
                "count": words("delimited_term_freq"),
            },
        }},
        "mappings": {"properties": {
            "number": {"type": "text", "analyzer": "number", "term_vector": payloads},
            "whole": {"type": "text", "analyzer": "whole", "term_vector": "with_positions_payloads"},
            "text": {"type": "text", "analyzer": "text", "term_vector": payloads},
            "kind": {"type": "text", "analyzer": "kind", "term_vector": payloads},
            "left_out": {"type": "text", "analyzer": "number", "term_vector": "with_positions"},
            "count": {"type": "text", "analyzer": "count", "index_options": "freqs", "term_vector": "yes"},
            "again": {"type": "text", "analyzer": "count", "index_options": "freqs"},
            "places": {"type": "text", "analyzer": "count"},
            "vectors": {
                "type": "text", "analyzer": "count", "index_options": "freqs", "term_vector": "with_positions",
            },
            "words": {"type": "token_count", "analyzer": "number"},
            "typed": {"type": "completion", "analyzer": "number"},
        }},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    index
}

async fn write(index: &str, id: u8, document: &Value) {
    let path = format!("/{index}/_doc/{id}?refresh=true");
    let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
    assert!(status.is_success(), "{answer}");
}

/// The words of `field` in document 1 as `word*frequency`, each with the payloads of its places.
async fn words(index: &str, field: &str, params: &str) -> String {
    let path = format!("/{index}/_termvectors/1?fields={field}{params}");
    let answer = ok("GET", &path, None).await;
    let terms = answer["term_vectors"][field]["terms"].as_object().unwrap();
    let shown = terms.iter().map(|(word, term)| {
        let places = term["tokens"].as_array().into_iter().flatten();
        let payloads: Vec<&str> = places
            .map(|place| place.get("payload").map_or("-", |it| it.as_str().unwrap()))
            .collect();
        format!("{word}*{} {}", term["term_freq"], payloads.join(" "))
    });
    let mut shown: Vec<String> = shown.collect();
    shown.sort();
    shown.join(", ")
}

/// A payload is shown in Base64 where the field keeps it. A field that is split again counts each word once.
#[rstest]
#[case::numbers("number", json!("a|1.5 b a|2"), "", "a*2 P8AAAA== QAAAAA==, b*1 -")]
#[case::whole_numbers("whole", json!("a|7 b|-1"), "", "a*1 AAAABw==, b*1 /////w==")]
#[case::texts("text", json!(["a/x b/", "a/é"]), "", "a*2 eA== w6k=, b*1 -")]
#[case::types("kind", json!("foo 1"), "", "1*1 PE5VTT4=, foo*1 PEFMUEhBTlVNPg==")]
#[case::not_asked_for("number", json!("a|1.5"), "&payloads=false", "a*1 -")]
#[case::alone("number", json!("a|1.5"), "&positions=false&offsets=false", "a*1 P8AAAA==")]
#[case::not_kept("left_out", json!("a|1.5"), "", "a*1 -")]
#[case::frequencies("count", json!("a|5 b a|2"), "", "a*7 , b*1 ")]
#[case::split_again("again", json!("a|5 b"), "", "a*1 -, b*1 -")]
#[tokio::test]
async fn words_of_a_document(
    #[case] field: &str,
    #[case] value: Value,
    #[case] params: &str,
    #[case] expected: &str,
) {
    let index = index().await;
    write(&index, 1, &json!({field: value})).await;
    assert_eq!(words(&index, field, params).await, expected);
    delete_index_quietly(&index).await;
}

/// The word that counts more often scores higher, in a text that is as long as all its counts.
#[tokio::test]
async fn frequencies_count_in_the_score() {
    let index = index().await;
    write(&index, 1, &json!({"again": "a|3 b c"})).await;
    write(&index, 2, &json!({"again": "a b"})).await;
    write(&index, 3, &json!({"again": ["a|300 b|2", "a|2"]})).await;
    let mut scores = Vec::new();
    for word in ["a", "b", "a|9"] {
        let body =
            json!({"query": {"match": {"again": word}}, "sort": ["_score"], "_source": false});
        let path = format!("/{index}/_search");
        let answer = ok("POST", &path, Some(&body.to_string())).await;
        let hits = answer["hits"]["hits"].as_array().unwrap().iter();
        let shown = hits.map(|hit| format!("{} {}", hit["_id"].as_str().unwrap(), hit["_score"]));
        scores.push(shown.collect::<Vec<_>>().join(", "));
    }
    let of_a = "3 0.13233474, 1 0.11981611, 2 0.101362616";
    assert_eq!(
        scores,
        [of_a, "2 0.101362616, 1 0.099397466, 3 0.056451112", of_a]
    );

    let path = format!("/{index}/_termvectors/3?fields=again&term_statistics=true");
    let answer = ok("GET", &path, None).await;
    let shown = &answer["term_vectors"]["again"];
    assert_eq!(shown["terms"]["a"]["ttf"], 306);
    assert_eq!(
        shown["field_statistics"],
        json!({"sum_doc_freq": 7, "doc_count": 3, "sum_ttf": 311})
    );
    delete_index_quietly(&index).await;
}

const ARGUMENT: &str = "illegal_argument_exception";
const NUMBER: &str = "number_format_exception";

#[rstest]
#[case::no_number("number", "b|2 a|x", 400, NUMBER, "For input string: \"x\"")]
#[case::no_text("number", "a|", 400, NUMBER, "empty String")]
#[case::no_whole_number("whole", "a|1.5", 400, NUMBER, "Unable to parse")]
#[case::no_frequency("again", "a|x", 400, NUMBER, "Unable to parse")]
#[case::empty_frequency("again", "a|", 400, NUMBER, "chars length is 0")]
#[case::never(
    "again",
    "a|0",
    400,
    ARGUMENT,
    "Term frequency must be 1 or greater; got 0"
)]
#[case::places(
    "places",
    "a|3",
    500,
    "illegal_state_exception",
    "field \"places\": cannot index positions while using custom TermFrequencyAttribute"
)]
#[case::vectors(
    "vectors",
    "a|3",
    400,
    ARGUMENT,
    "field \"vectors\": cannot index term vector positions while using custom TermFrequencyAttribute"
)]
#[case::token_count(
    "words",
    "a|x",
    400,
    "mapper_parsing_exception",
    "failed to parse field [words] of type [integer] in document with id '1'. Preview of field's value: 'a|x'"
)]
#[case::completion("typed", "a|x", 400, NUMBER, "For input string: \"x\"")]
#[tokio::test]
async fn documents_that_no_index_takes(
    #[case] field: &str,
    #[case] text: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let index = index().await;
    let document = json!({field: text}).to_string();
    let path = format!("/{index}/_doc/1");
    let expected = (status, kind.to_owned(), reason.to_owned());
    assert_eq!(refused("PUT", &path, Some(&document)).await, expected);
    delete_index_quietly(&index).await;
}

/// A document that is only in the request is not indexed, but its words are read.
#[tokio::test]
async fn documents_that_are_only_asked_about() {
    let index = index().await;
    let path = format!("/{index}/_termvectors");
    let body = json!({"doc": {"places": "a|3 b"}}).to_string();
    let answer = ok("POST", &path, Some(&body)).await;
    assert_eq!(
        answer["term_vectors"]["places"]["terms"]["a"]["term_freq"],
        1
    );

    let body = json!({"doc": {"places": "a|x b"}}).to_string();
    let (status, answer) = call("POST", &path, Some(&body)).await;
    assert_eq!(status, 500);
    let error = &answer["error"];
    assert_eq!(
        (&error["type"], &error["reason"]),
        (
            &json!("exception"),
            &json!("failed to execute term vector request")
        )
    );
    assert_eq!(
        error["caused_by"],
        json!({"type": NUMBER, "reason": "Unable to parse"})
    );
    delete_index_quietly(&index).await;
}

/// Each query that reads the text says why it cannot.
#[rstest]
#[case::a_match(json!({"match": {"number": {"query": "a|x", "lenient": true}}}))]
#[case::phrase(json!({"match_phrase": {"number": "a|x b"}}))]
#[case::phrase_prefix(json!({"match_phrase_prefix": {"number": "a|x b"}}))]
#[case::bool_prefix(json!({"match_bool_prefix": {"number": "a|x b"}}))]
#[case::cross_fields(json!({"multi_match": {"query": "a|x", "fields": ["number", "left_out"], "type": "cross_fields"}}))]
#[case::combined_fields(json!({"combined_fields": {"query": "a|x", "fields": ["number", "left_out"]}}))]
#[case::query_string(json!({"query_string": {"query": "number:a|x"}}))]
#[case::with_a_minimum(json!({"query_string": {"query": "a|x b", "fields": ["number"], "minimum_should_match": 1}}))]
#[case::intervals(json!({"intervals": {"number": {"match": {"query": "a|x"}}}}))]
#[case::clause(json!({"bool": {"should": [{"match": {"kind": "a"}}, {"match": {"number": "a|x"}}]}}))]
#[tokio::test]
async fn queries_that_cannot_read_their_text(#[case] query: Value) {
    let index = index().await;
    let body = json!({"query": query}).to_string();
    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
    assert_eq!(status, 400, "{answer}");
    let reason = &answer["error"]["failed_shards"][0]["reason"];
    assert_eq!(reason["type"], "query_shard_exception");
    assert_eq!(
        reason["reason"],
        "failed to create query: For input string: \"x\""
    );
    assert_eq!(
        reason["caused_by"],
        json!({"type": NUMBER, "reason": "For input string: \"x\""})
    );
    delete_index_quietly(&index).await;
}

/// `explain` shows the payload of each token once a filter has set them, and how often a token counts.
#[tokio::test]
async fn attributes_of_tokens() {
    let body = json!({
        "tokenizer": {"type": "char_group", "tokenize_on_chars": ["whitespace"]},
        "filter": ["delimited_term_freq", {"type": "delimited_payload", "delimiter": "/", "encoding": "identity"}],
        "text": "a/x|3 b", "explain": true, "attributes": ["payload", "termFrequency"],
    });
    let answer = ok("POST", "/_analyze", Some(&body.to_string())).await;
    let shown = |tokens: &Value| {
        let tokens = tokens.as_array().unwrap().iter();
        let shown = tokens.map(|token| {
            json!([
                token["token"],
                token.get("termFrequency"),
                token.get("payload")
            ])
            .to_string()
        });
        shown.collect::<Vec<_>>().join(" ")
    };
    let detail = &answer["detail"];
    let filters = &detail["tokenfilters"];
    assert_eq!(
        shown(&detail["tokenizer"]["tokens"]),
        r#"["a/x|3",null,null] ["b",null,null]"#
    );
    assert_eq!(
        shown(&filters[0]["tokens"]),
        r#"["a/x",3,null] ["b",1,null]"#
    );
    assert_eq!(
        shown(&filters[1]["tokens"]),
        r#"["a",3,"[78]"] ["b",1,null]"#
    );
    assert_eq!(filters[0]["tokens"][0].get("payload"), None);
    assert_eq!(filters[1]["tokens"][1].get("payload"), Some(&Value::Null));
}

/// `type_as_payload` has a name and no definition. A delimiter is one character, of which `delimited_payload` takes the first.
#[rstest]
#[case::type_as_payload(json!({"type": "type_as_payload"}), "Unknown filter type [type_as_payload] for [f]")]
#[case::long_delimiter(
    json!({"type": "delimited_term_freq", "delimiter": "ab"}),
    "Setting [delimiter] must be a single, non-null character. [ab] was provided."
)]
#[tokio::test]
async fn definitions_that_no_index_takes(#[case] filter: Value, #[case] reason: &str) {
    let index = unique_name("payloads");
    let body = json!({"settings": {"analysis": {"filter": {"f": filter}}}}).to_string();
    let expected = (400, ARGUMENT.to_owned(), reason.to_owned());
    assert_eq!(
        refused("PUT", &format!("/{index}"), Some(&body)).await,
        expected
    );
    delete_index_quietly(&index).await;
}
