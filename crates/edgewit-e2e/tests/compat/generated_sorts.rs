//! Generated field sorts: a fixed pseudo-random corpus of 3000 documents in two refreshes, so that each segment spans
//! more than one block of 1024 documents, and a fixed pseudo-random set of sorted searches over it. Hand-written cases
//! name the behaviors; these catch the combinations nobody wrote: ties across blocks, a missing
//! value first or last, several values in a document, dates that grow with the document id (so the best block is
//! the last one), a filter that leaves blocks empty, `from`, and a count that stops early.
//!
//! Each snapshot line is one search body, `hits.total`, and the hits as `id:sort` in the order they came.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{generated::Random, transcript::Transcript};

const STATUS: [i64; 5] = [200, 200, 304, 404, 500];
/// 2026-01-01T00:00:00Z.
const START: u64 = 1_767_225_600_000;

fn mapping() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"dynamic": "strict", "properties": {
            "n": {"type": "long"},
            "st": {"type": "integer"},
            "at": {"type": "date"},
        }},
    })
}

fn document(random: &mut Random, id: u64) -> Value {
    let mut doc = Map::new();
    if random.chance(5) {
        doc.insert(
            "n".into(),
            json!([random.below(5_000), random.below(5_000)]),
        );
    } else if random.chance(90) {
        doc.insert(
            "n".into(),
            json!(i64::try_from(random.below(5_000)).unwrap() - 100),
        );
    }
    doc.insert("st".into(), random.pick(&STATUS).into());
    if random.chance(97) {
        // Mostly growing with the id, as logs do, a few seconds out of order.
        let at = START + id * 60_000 + u64::try_from(random.below(90)).unwrap() * 1_000;
        doc.insert("at".into(), at.into());
    }
    Value::Object(doc)
}

fn sort_entry(random: &mut Random) -> Value {
    let field = random.pick(&["n", "st", "at"]);
    let order = random.pick(&["asc", "desc"]);
    if random.chance(25) {
        json!({field: {"order": order, "missing": random.pick(&["_first", "_last"])}})
    } else {
        json!({field: order})
    }
}

fn search(random: &mut Random) -> Value {
    let mut sort = vec![sort_entry(random)];
    if random.chance(25) {
        sort.push(sort_entry(random));
    }
    let mut body = json!({"sort": sort, "size": random.pick(&[1, 3, 10, 25]), "_source": false});
    if random.chance(25) {
        body["from"] = json!(random.pick(&[2, 7]));
    }
    match random.below(6) {
        0 => body["query"] = json!({"term": {"st": random.pick(&STATUS)}}),
        1 => body["query"] = json!({"range": {"n": {"gte": 1_000, "lt": 1_400}}}),
        2 => {
            body["query"] = json!({"range": {"at": {"gte": START + 900 * 60_000, "lt": START + 1_700 * 60_000}}});
        }
        _ => {}
    }
    match random.below(5) {
        0 => body["track_total_hits"] = json!(true),
        1 => body["track_total_hits"] = json!(5),
        _ => {}
    }
    body
}

/// `hits.total` and the hits as `id:sort`, in order, or the error type.
fn summary(response: &Value) -> String {
    let Some(hits) = response["hits"]["hits"].as_array() else {
        return format!("error {}", response["error"]["type"]);
    };
    let hits: Vec<String> = hits
        .iter()
        .map(|hit| format!("{}:{}", hit["_id"].as_str().unwrap(), hit["sort"]))
        .collect();
    format!("{} {}", response["hits"]["total"], hits.join(" "))
}

/// Loads the seeded corpus in two refreshes into a fresh index and returns one line per generated search. Ties
/// between the two segments follow the order they were written in, as Lucene's doc ids do (#134).
async fn run(prefix: &str, seed: u64) -> Vec<String> {
    let mut random = Random(seed);
    let mut t = Transcript::create(prefix, &mapping()).await;
    for ids in [0..1_500, 1_500..3_000] {
        let mut bulk = String::new();
        for id in ids {
            let doc = document(&mut random, id);
            writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
        }
        t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    }
    let mut lines = Vec::new();
    // Ties on the first key whose winners hide in later blocks, before the generated searches.
    let fixed = [
        json!({"sort": [{"st": "asc"}, {"at": "desc"}], "size": 10, "_source": false}),
        json!({"sort": [{"st": "desc"}, {"n": "asc"}], "size": 10, "_source": false}),
        json!({"sort": [{"st": "asc"}, {"n": {"order": "desc", "missing": "_first"}}], "size": 5, "_source": false}),
    ];
    let generated = std::iter::repeat_with(|| search(&mut random)).take(40);
    for body in fixed.into_iter().chain(generated) {
        let response = t
            .send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
        lines.push(format!("{body} => {}", summary(&response)));
    }
    t.finish().await;
    lines
}

#[tokio::test]
async fn generated_field_sorts_match_opensearch() {
    assert_json_snapshot!(run("gen-sorts", 0x5eed_0021).await);
}
