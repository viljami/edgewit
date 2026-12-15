//! Generated phrase searches that want only the best hits: a fixed pseudo-random corpus of 3000 short texts in one
//! refresh, so one segment (ties between segments follow their order, which Edgewit does not keep yet: #134), and a
//! fixed pseudo-random set of `match_phrase` searches over it with a small `size` and a count that stops early or
//! not at all. These are the searches where Edgewit passes over
//! documents that cannot reach the hits; `generated` checks every hit of every match instead.
//!
//! Each snapshot line is one search body, `hits.total`, and the hits as `id:score` in the order they came.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match-phrase/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{generated::Random, transcript::Transcript};

/// Few words, the first ones most often, so phrases of two or three of them are common.
const WORDS: [&str; 8] = [
    "get", "images", "english", "gif", "get", "images", "french", "index",
];

fn mapping() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"dynamic": "strict", "properties": {"t": {"type": "text"}}},
    })
}

fn text(random: &mut Random, low: usize, high: usize) -> String {
    let n = random.between(low, high);
    (0..n)
        .map(|_| random.pick(&WORDS))
        .collect::<Vec<_>>()
        .join(" ")
}

fn search(random: &mut Random) -> Value {
    let words = text(random, 2, 3);
    let mut query = match random.below(6) {
        0 => json!({"match_phrase": {"t": {"query": words, "slop": random.between(1, 2)}}}),
        1 => json!({"match_phrase": {"t": {"query": words, "boost": 3}}}),
        _ => json!({"match_phrase": {"t": words}}),
    };
    if random.chance(20) {
        query = json!({"bool": {"should": [query, {"match": {"t": random.pick(&WORDS)}}]}});
    }
    let mut body = json!({"query": query, "size": random.pick(&[1, 3, 10]), "_source": false});
    match random.below(4) {
        0 => body["track_total_hits"] = json!(false),
        1 => body["track_total_hits"] = json!(random.pick(&[5, 100])),
        2 => body["track_total_hits"] = json!(true),
        _ => {}
    }
    body
}

/// `hits.total` and the hits as `id:score`, in order, or the error type.
fn summary(response: &Value) -> String {
    let Some(hits) = response["hits"]["hits"].as_array() else {
        return format!("error {}", response["error"]["type"]);
    };
    let hits: Vec<String> = hits
        .iter()
        .map(|hit| format!("{}:{}", hit["_id"].as_str().unwrap(), hit["_score"]))
        .collect();
    format!("{} {}", response["hits"]["total"], hits.join(" "))
}

/// Loads the seeded corpus in one refresh into a fresh index and returns one line per generated search.
async fn run(prefix: &str, seed: u64) -> Vec<String> {
    let mut random = Random(seed);
    let mut t = Transcript::create(prefix, &mapping()).await;
    let mut bulk = String::new();
    for id in 0..3_000 {
        let doc = json!({"t": text(&mut random, 1, 12)});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    let mut lines = Vec::new();
    for body in std::iter::repeat_with(|| search(&mut random)).take(50) {
        let response = t
            .send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
        lines.push(format!("{body} => {}", summary(&response)));
    }
    t.finish().await;
    lines
}

#[tokio::test]
async fn generated_phrases_match_opensearch() {
    assert_json_snapshot!(run("gen-phrases", 0x5eed_0041).await);
}
