//! The language analyzers word by word, as OpenSearch 3.10.1 answers them, and searches on fields that use them.
//! <https://docs.opensearch.org/3.10/analyzers/language-analyzers/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Lines of the word list sent as one text: OpenSearch answers at most 10,000 tokens a request.
const LINES: usize = 200;

/// The tokens `analyzer` makes of `text`: token, offsets and position.
async fn tokens(analyzer: &str, text: &str) -> Vec<(String, usize, usize, usize)> {
    let body = json!({"analyzer": analyzer, "text": text}).to_string();
    let answer = ok("POST", "/_analyze", Some(&body)).await;
    let number = |token: &Value, key: &str| usize::try_from(token[key].as_u64().unwrap()).unwrap();
    answer["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|token| {
            (
                token["token"].as_str().unwrap().to_owned(),
                number(token, "start_offset"),
                number(token, "end_offset"),
                number(token, "position"),
            )
        })
        .collect()
}

/// Every word of a list becomes the stem in the file beside it, at its own offsets and position.
#[rstest]
#[case::finnish(
    "finnish",
    include_str!("words/finnish.txt"),
    include_str!("words/finnish.stems.txt")
)]
#[case::english(
    "english",
    include_str!("words/english.txt"),
    include_str!("words/english.stems.txt")
)]
#[tokio::test]
async fn every_word_has_opensearchs_token(
    #[case] analyzer: &str,
    #[case] words: &str,
    #[case] stems: &str,
) {
    let (words, stems): (Vec<&str>, Vec<&str>) = (words.lines().collect(), stems.lines().collect());
    assert_eq!(words.len(), stems.len());
    let mut compared = 0;
    for (words, stems) in words.chunks(LINES).zip(stems.chunks(LINES)) {
        let text = words.join(" ");
        let stems = stems.join(" ");
        assert_eq!(text.split(' ').count(), stems.split(' ').count());
        let mut expected = Vec::new();
        let mut start = 0;
        for (position, (word, stem)) in text.split(' ').zip(stems.split(' ')).enumerate() {
            let end = start + word.encode_utf16().count();
            if stem != "-" {
                expected.push((stem.to_owned(), start, end, position));
            }
            start = end + 1;
            compared += 1;
        }
        let found = tokens(analyzer, &text).await;
        let wrong: Vec<_> = found
            .iter()
            .zip(&expected)
            .filter(|(a, b)| a != b)
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
        assert_eq!(found.len(), expected.len());
    }
    assert!(compared >= 20_000, "{compared}");
}

#[tokio::test]
async fn the_english_possessive_and_several_filters_apply() {
    let english = tokens("english", "The dogs' O’Neil’s ’s").await;
    let body = json!({"tokenizer": "standard", "filter": ["lowercase", "stop"], "text": "The Fox"});
    let filtered = ok("POST", "/_analyze", Some(&body.to_string())).await;

    assert_eq!(
        english,
        [
            ("dog".to_owned(), 4, 8, 1),
            ("o’neil".to_owned(), 10, 18, 2),
            ("s".to_owned(), 20, 21, 3)
        ]
    );
    assert_eq!(
        filtered["tokens"],
        json!([{"token": "fox", "start_offset": 4, "end_offset": 7, "type": "<ALPHANUM>", "position": 1}])
    );
}

#[tokio::test]
async fn explain_shows_the_keyword_attribute_of_a_stemming_analyzer() {
    let body = json!({"analyzer": "finnish", "text": "Taloissamme ja", "explain": true});
    let answer = ok("POST", "/_analyze", Some(&body.to_string())).await;

    assert_eq!(
        answer["detail"],
        json!({"custom_analyzer": false, "analyzer": {"name": "finnish", "tokens": [{
            "token": "talo", "start_offset": 0, "end_offset": 11, "type": "<ALPHANUM>", "position": 0,
            "bytes": "[74 61 6c 6f]", "keyword": false, "positionLength": 1, "termFrequency": 1,
        }]}})
    );
}

const ENGLISH: &str = "The runner's dogs were Running to the skies";
const FINNISH: &str = "Suurissa taloissamme asuu koiria ja kissoja";

/// What each query finds in one document, and what `highlight` marks. `e` is `english`, `f` is `finnish`, and `s` is
/// `standard` searched with `english`.
#[rstest]
#[case::other_forms(json!({"match": {"e": "runs dog"}}),
    json!({"e": ["The runner's <em>dogs</em> were <em>Running</em> to the skies"]}))]
#[case::phrase(json!({"match_phrase": {"e": "dog were running"}}),
    json!({"e": ["The runner's <em>dogs</em> <em>were</em> <em>Running</em> to the skies"]}))]
#[case::term_is_the_stem(json!({"term": {"e": "run"}}),
    json!({"e": ["The runner's dogs were <em>Running</em> to the skies"]}))]
#[case::prefix_of_a_stem(json!({"prefix": {"e": "run"}}),
    json!({"e": ["The <em>runner's</em> dogs were <em>Running</em> to the skies"]}))]
#[case::wildcard(json!({"wildcard": {"e": "sk*"}}),
    json!({"e": ["The runner's dogs were Running to the <em>skies</em>"]}))]
#[case::query_string(json!({"query_string": {"query": "e:runs AND e:sk*"}}),
    json!({"e": ["The runner's dogs were <em>Running</em> to the <em>skies</em>"]}))]
#[case::finnish(json!({"match": {"f": "talo"}}),
    json!({"f": ["Suurissa <em>taloissamme</em> asuu koiria ja kissoja"]}))]
#[case::search_analyzer(json!({"match": {"s": "running"}}), json!({"s": ["<em>run</em> running"]}))]
#[case::several_fields(json!({"multi_match": {"query": "talon running", "fields": ["e", "f"]}}),
    json!({"e": ["The runner's dogs were <em>Running</em> to the skies"],
        "f": ["Suurissa <em>taloissamme</em> asuu koiria ja kissoja"]}))]
#[case::word_that_is_no_stem(json!({"term": {"e": "running"}}), Value::Null)]
#[case::prefix_longer_than_the_stem(json!({"prefix": {"e": "runni"}}), Value::Null)]
#[case::stop_word(json!({"match": {"e": "the"}}), Value::Null)]
#[case::other_analyzer(json!({"match": {"e": {"query": "running", "analyzer": "standard"}}}), Value::Null)]
#[tokio::test]
async fn searches_find_and_mark_the_other_forms_of_a_word(
    #[case] query: Value,
    #[case] marked: Value,
) {
    let index = unique_name("languages");
    let mappings = json!({"mappings": {"properties": {
        "e": {"type": "text", "analyzer": "english"},
        "f": {"type": "text", "analyzer": "finnish"},
        "s": {"type": "text", "analyzer": "standard", "search_analyzer": "english"},
    }}});
    put_index(&index, Some(&mappings)).await;
    let document = json!({"e": ENGLISH, "f": FINNISH, "s": "run running"}).to_string();
    let path = format!("/{index}/_doc/1?refresh=true");
    assert_eq!(call("PUT", &path, Some(&document)).await.0, 201);
    let body = json!({"query": query, "highlight": {"fields": {"*": {}}}}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;

    assert_eq!(answer["hits"]["hits"][0]["highlight"], marked);
    let found = u64::from(!marked.is_null());
    assert_eq!(answer["hits"]["total"]["value"], found);
}
