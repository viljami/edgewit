//! Generated searches on words of which some share a place: a fixed pseudo-random corpus, and a fixed pseudo-random set
//! of `match`, phrase, `multi_match` and `query_string` searches whose analyzers add synonyms, parts, pairs and starts.
//!
//! Each snapshot line is one query, `hits.total`, and every hit as `id:score`, by id: the order of equal scores is not
//! what this checks, and a sum may differ in its last digit, so scores have five.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/synonym-graph/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{generated::Random, stacked_words::body, transcript::Transcript};

const WORDS: [&str; 15] = [
    "a", "the", "ny", "new", "york", "big", "apple", "pie", "fast", "quick", "wi-fi", "wi", "fi",
    "wifi", "new york",
];

const ANALYZERS: [&str; 7] = [
    "words",
    "flat",
    "graph",
    "graph_stop",
    "parts",
    "pairs",
    "starts",
];

const FIELDS: [&str; 5] = ["t", "syn", "parts", "pairs", "starts"];

fn text(random: &mut Random, low: usize, high: usize) -> String {
    let n = random.between(low, high);
    let words: Vec<&str> = (0..n).map(|_| random.pick(&WORDS)).collect();
    words.join(" ")
}

fn query(random: &mut Random) -> Value {
    let mut settings = json!({"query": text(random, 1, 5), "analyzer": random.pick(&ANALYZERS)});
    if random.chance(15) {
        settings["boost"] = json!(2.5);
    }
    let kind = random.pick(&[
        "match",
        "match",
        "match_phrase",
        "match_phrase",
        "match_phrase_prefix",
        "match_bool_prefix",
        "multi_match",
        "query_string",
    ]);
    match kind {
        "match" | "match_bool_prefix" => {
            if random.chance(40) {
                settings["operator"] = json!("and");
            }
            if random.chance(20) {
                settings["minimum_should_match"] = json!(random.pick(&["2", "60%", "-1"]));
            }
            if kind == "match" && random.chance(30) {
                settings["auto_generate_synonyms_phrase_query"] = json!(false);
            }
        }
        "match_phrase" | "match_phrase_prefix" => {
            if random.chance(40) {
                settings["slop"] = json!(random.between(1, 3));
            }
            if kind == "match_phrase_prefix" && random.chance(30) {
                settings["max_expansions"] = json!(random.between(1, 3));
            }
        }
        _ => {
            settings["fields"] = json!(["t", random.pick(&FIELDS[1..])]);
            if kind == "multi_match" {
                let types = [
                    "best_fields",
                    "most_fields",
                    "cross_fields",
                    "phrase",
                    "phrase_prefix",
                ];
                settings["type"] = json!(random.pick(&types));
            } else {
                settings["default_operator"] = json!(random.pick(&["and", "or"]));
            }
            return json!({kind: settings});
        }
    }
    json!({kind: {random.pick(&FIELDS): settings}})
}

/// `hits.total` and the hits as `id:score`, by id, or the error.
fn summary(response: &Value) -> String {
    let Some(hits) = response["hits"]["hits"].as_array() else {
        return format!("error {}", response["error"]["root_cause"][0]["reason"]);
    };
    let mut hits: Vec<String> = hits
        .iter()
        .map(|hit| {
            format!(
                "{}:{:.4e}",
                hit["_id"].as_str().unwrap(),
                hit["_score"].as_f64().unwrap()
            )
        })
        .collect();
    hits.sort();
    format!("{} {}", response["hits"]["total"]["value"], hits.join(" "))
}

async fn run(prefix: &str, seed: u64) -> Vec<String> {
    let mut random = Random(seed);
    let mut t = Transcript::create(prefix, &body()).await;
    let mut bulk = String::new();
    for id in 10..50 {
        let text = text(&mut random, 1, 7);
        let document =
            json!({"t": text, "syn": text, "parts": text, "pairs": text, "starts": text});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    let mut lines = Vec::new();
    for query in std::iter::repeat_with(|| query(&mut random)).take(150) {
        let body = json!({"query": query, "size": 40, "_source": false}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        lines.push(format!("{query} => {}", summary(&answer)));
    }
    t.finish().await;
    lines
}

#[tokio::test]
async fn generated_synonyms_match_opensearch() {
    assert_json_snapshot!(run("gen-synonyms", 0x5eed_0141).await);
}
