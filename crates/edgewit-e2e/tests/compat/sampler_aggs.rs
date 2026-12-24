//! `sampler` and `diversified_sampler`.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/sampler/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/diversified-sampler/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    bucket_aggs::{with, x},
    significant_aggs::{answers, reports},
};

/// What a sample has: its levels, and how many of each kind.
fn inside() -> Value {
    json!({"level": {"sum": {"field": "level"}}, "kinds": {"terms": {"field": "kind"}}})
}

fn sampler(body: Value) -> Value {
    with("sampler", body, inside())
}

fn diversified(body: Value) -> Value {
    with("diversified_sampler", body, inside())
}

/// The best documents are those with the word twice, and among equals those written first. Each shard has a sample.
#[rstest]
#[case::one_shard(1, "the_best_documents_of_one_shard")]
#[case::three_shards(3, "the_best_documents_of_three_shards")]
#[tokio::test]
async fn the_best_documents(#[case] shards: u32, #[case] name: &str) {
    let small = json!({"s": {"sampler": {"shard_size": 4}, "aggs": inside()}});
    let shown = answers(
        reports(shards).await,
        "flood fire",
        [
            ("a hundred", sampler(json!({}))),
            ("ten", sampler(json!({"shard_size": 10}))),
            ("all", sampler(json!({"shard_size": 100_000}))),
            (
                "in each bucket",
                with("terms", json!({"field": "level"}), small.clone()),
            ),
            (
                "in another sample",
                with("sampler", json!({"shard_size": 9}), small.clone()),
            ),
            ("of every document", with("global", json!({}), small)),
            (
                "words of a sample",
                with(
                    "sampler",
                    json!({"shard_size": 30}),
                    json!({"words": {"significant_text": {"field": "words", "filter_duplicate_text": true, "size": 60}}}),
                ),
            ),
        ],
    );
    insta::assert_json_snapshot!(name, shown.await);
}

/// A diversified sample has at most so many documents of each value, the best ones.
#[tokio::test]
async fn the_best_documents_of_each_value() {
    let two = |field: &str| diversified(json!({"field": field, "max_docs_per_value": 2}));
    let shown = answers(
        reports(1).await,
        "flood fire",
        [
            ("one of each", diversified(json!({"field": "kind"}))),
            ("two of each word", two("kind")),
            ("two of each number", two("level")),
            ("two of each fraction", two("x")),
            ("two of each date", two("day")),
            ("two of each boolean", two("ok")),
            (
                "few",
                diversified(json!({"field": "level", "max_docs_per_value": 2, "shard_size": 5})),
            ),
            (
                "none",
                diversified(json!({"field": "kind", "max_docs_per_value": 0})),
            ),
            (
                "a hint",
                diversified(json!({"field": "kind", "execution_hint": "bytes_hash"})),
            ),
            ("no such field", diversified(json!({"field": "none"}))),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn refused_samples() {
    let shown = answers(
        reports(1).await,
        "flood",
        [
            ("nothing inside", x("sampler", json!({}))),
            (
                "nothing inside, on a field that is not there",
                x("diversified_sampler", json!({"field": "none"})),
            ),
            ("no document", sampler(json!({"shard_size": 0}))),
            ("a size in quotes", sampler(json!({"shard_size": "5"}))),
            ("an unknown option", sampler(json!({"size": 5}))),
            ("no field", diversified(json!({}))),
            (
                "an unknown option of a diversified one",
                diversified(json!({"field": "kind", "size": 5})),
            ),
            (
                "less than none of a value",
                diversified(json!({"field": "kind", "max_docs_per_value": -1})),
            ),
            (
                "an unknown hint",
                diversified(json!({"field": "kind", "execution_hint": "x"})),
            ),
            ("several values", diversified(json!({"field": "causes"}))),
            ("addresses", diversified(json!({"field": "ip"}))),
            ("a text", diversified(json!({"field": "words"}))),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}
