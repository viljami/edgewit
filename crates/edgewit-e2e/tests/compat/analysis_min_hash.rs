//! `min_hash`: near copies of a text have most of their hashes in common, texts with the same words in another order few,
//! as in OpenSearch 3.10.1.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/min-hash/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    analyzed::places,
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const ARTICLES: [&str; 4] = [
    "The harbour bridge closes on Monday for repairs that take until spring, the city said on Friday. Buses take the tunnel, and cyclists get a ferry every ten minutes.",
    // One word is another.
    "The harbour bridge closes on Monday for repairs that take until summer, the city said on Friday. Buses take the tunnel, and cyclists get a ferry every ten minutes.",
    // Nearly the same words, in other sentences.
    "Cyclists get a ferry when the bridge closes: the city said on Friday that repairs take until spring, and that buses use the harbour tunnel from Monday.",
    "The city opens a library in the old harbour hall on Friday.",
];

/// An index of [`ARTICLES`] with the ids 1 to 4, whose `text.copies` holds the smallest hashes of three words in a row.
async fn with_articles() -> String {
    let index = unique_name("min-hash");
    let body = json!({
        "settings": {"analysis": {
            "filter": {
                "three_words": {
                    "type": "shingle", "min_shingle_size": 3, "max_shingle_size": 3, "output_unigrams": false
                },
                "smallest": {"type": "min_hash", "bucket_count": 64},
            },
            "analyzer": {
                "copies": {"tokenizer": "standard", "filter": ["lowercase", "three_words", "smallest"]}
            },
        }},
        "mappings": {"properties": {
            "text": {"type": "text", "fields": {"copies": {"type": "text", "analyzer": "copies"}}},
        }},
    });
    put_index(&index, Some(&body)).await;
    for (number, text) in (1..).zip(ARTICLES) {
        let path = format!("/{index}/_doc/{number}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&json!({"text": text}).to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    index
}

/// What the articles have in common with the first, over `share` of its hashes or words in `field`.
fn like_the_first(field: &str, share: &str) -> Value {
    json!({"more_like_this": {
        "fields": [field], "like": {"_id": "1"}, "min_term_freq": 1, "min_doc_freq": 1, "max_query_terms": 64,
        "minimum_should_match": share,
    }})
}

#[rstest]
#[case::the_words_find_the_same_words(like_the_first("text", "50%"), &["2", "3"])]
#[case::the_hashes_find_the_copy(like_the_first("text.copies", "50%"), &["2"])]
#[case::one_hash_is_enough(like_the_first("text.copies", "1%"), &["2", "3"])]
// All hashes stand at one place, so that `match` takes them as one word.
#[case::a_match_asks_for_any(
    json!({"match": {"text.copies": {"query": ARTICLES[0], "operator": "and"}}}), &["1", "2", "3"]
)]
#[tokio::test]
async fn near_copies_have_hashes_in_common(#[case] query: Value, #[case] expected: &[&str]) {
    let index = with_articles().await;

    let body = json!({"query": query, "_source": false}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;

    let hits = answer["hits"]["hits"].as_array().unwrap();
    let ids: Vec<&str> = hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    delete_index_quietly(&index).await;
    assert_eq!(ids, expected);
}

#[rstest]
#[case::one_hash(json!({"bucket_count": 1}), &["\u{495c}\u{b2d4}\u{5205}\u{b195}\u{ef0e}\u{d2aa}\u{3c78}\u{f487} 0-43 @0"])]
#[case::two_hashes(json!({"hash_count": 2, "bucket_count": 1}), &[
    "\0\0\u{495c}\u{b2d4}\u{5205}\u{b195}\u{ef0e}\u{d2aa} 0-43 @0",
    "\0\u{1}\u{191a}\u{0633}\u{b3ed}\u{d122}\u{2b55}\u{3c22} 0-43 @0",
])]
#[tokio::test]
async fn the_tokens_are_the_bits_of_the_hashes(
    #[case] mut filter: Value,
    #[case] expected: &[&str],
) {
    filter["type"] = json!("min_hash");
    let text = "the quick brown fox jumps over the lazy dog";
    let body = json!({"tokenizer": "standard", "filter": [filter], "text": text});

    assert_eq!(places("/_analyze", &body).await, expected);
}
