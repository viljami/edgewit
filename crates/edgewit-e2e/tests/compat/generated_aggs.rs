//! Generated aggregations: a fixed pseudo-random corpus, loaded in three refreshes so that it spans several segments,
//! and a fixed pseudo-random set of bucket aggregations with metrics and buckets nested in them. Hand-written cases
//! name the behaviors; these catch the combinations nobody thought to write (a keyword's ordinals that differ from
//! segment to segment, a sparse filter, several values in a document, a missing value in a nested bucket).
//!
//! Each snapshot line is one search body and the `aggregations` object of its response.
//! <https://docs.opensearch.org/3.10/aggregations/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{generated::Random, transcript::Transcript};

const KEYS: [&str; 8] = ["a", "b", "c", "d", "B", "x-1", "x-2", "zz"];
const STATUS: [i64; 6] = [200, 200, 200, 404, 500, 301];
/// 2026-01-01T00:00:00Z.
const START: u64 = 1_767_225_600_000;
const HOUR: u64 = 3_600_000;

fn mapping() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"dynamic": "strict", "properties": {
            "k": {"type": "keyword"},
            "tags": {"type": "keyword"},
            "n": {"type": "long"},
            "st": {"type": "integer"},
            "price": {"type": "double"},
            "at": {"type": "date"},
        }},
    })
}

fn document(random: &mut Random) -> Value {
    let mut doc = Map::new();
    if random.chance(85) {
        doc.insert("k".into(), random.pick(&KEYS).into());
    }
    if random.chance(60) {
        // Distinct: OpenSearch counts a keyword once per document however often it repeats there (#132).
        let mut tags: Vec<&str> = (0..random.between(0, 3))
            .map(|_| random.pick(&KEYS))
            .collect();
        tags.sort_unstable();
        tags.dedup();
        doc.insert("tags".into(), tags.into());
    }
    if random.chance(10) {
        doc.insert("n".into(), json!([random.below(220), random.below(220)]));
    } else if random.chance(85) {
        doc.insert(
            "n".into(),
            json!(i64::try_from(random.below(220)).unwrap() - 20),
        );
    }
    doc.insert("st".into(), random.pick(&STATUS).into());
    if random.chance(90) {
        // Quarters add up exactly in any order, so sums do not depend on how segments merged.
        let quarters = i32::try_from(random.below(40_000)).unwrap() - 2_000;
        doc.insert("price".into(), json!(f64::from(quarters) / 4.0));
    }
    if random.chance(95) {
        let at = START
            + u64::try_from(random.below(10 * 24)).unwrap() * HOUR
            + u64::try_from(random.below(3_600)).unwrap() * 1_000;
        doc.insert("at".into(), at.into());
    }
    Value::Object(doc)
}

fn metric(random: &mut Random) -> Value {
    let field = random.pick(&["n", "price", "st"]);
    match random.below(9) {
        0 => json!({"avg": {"field": field}}),
        1 => json!({"min": {"field": field}}),
        2 => json!({"max": {"field": field}}),
        3 => json!({"sum": {"field": field}}),
        4 => json!({"stats": {"field": field}}),
        5 => json!({"value_count": {"field": random.pick(&["n", "k", "tags"])}}),
        6 => json!({"cardinality": {"field": random.pick(&["n", "k", "tags", "st"])}}),
        7 => json!({"percentiles": {"field": field, "percents": [50, 95]}}),
        _ => json!({"avg": {"field": field, "missing": 1}}),
    }
}

fn bucketing(random: &mut Random) -> Value {
    match random.below(10) {
        0..=2 => {
            let mut terms = json!({"field": random.pick(&["k", "tags", "n", "st"]), "size": random.between(1, 10)});
            if random.chance(30) {
                terms["order"] = json!({"_key": random.pick(&["asc", "desc"])});
            }
            if random.chance(20) {
                // A number field's `missing` must parse as one (#133).
                let keyword = matches!(terms["field"].as_str(), Some("k" | "tags"));
                terms["missing"] = json!(if keyword { "none" } else { "7" });
            }
            json!({"terms": terms})
        }
        3 | 4 => {
            let field = random.pick(&["n", "price"]);
            let intervals = if field == "n" {
                [2.5, 5.0, 10.0]
            } else {
                [500.0, 1000.0, 2500.0]
            };
            let mut histogram = json!({"field": field, "interval": random.pick(&intervals)});
            if random.chance(30) {
                histogram["offset"] = json!(random.pick(&[1, 3]));
            }
            if random.chance(30) {
                histogram["min_doc_count"] = json!(1);
            }
            json!({"histogram": histogram})
        }
        5..=7 => {
            let mut histogram = json!({"field": "at"});
            if random.chance(50) {
                histogram["calendar_interval"] = json!(random.pick(&["day", "week", "month"]));
            } else {
                histogram["fixed_interval"] = json!(random.pick(&["12h", "3d", "6h"]));
                histogram["min_doc_count"] = json!(1);
            }
            json!({"date_histogram": histogram})
        }
        _ => json!({"range": {
            "field": random.pick(&["n", "price"]),
            "ranges": [{"to": 50}, {"from": 50, "to": random.pick(&[100, 120])}, {"from": 100}],
        }}),
    }
}

fn search(random: &mut Random) -> Value {
    let mut agg = bucketing(random);
    let mut subs = Map::new();
    if random.chance(60) {
        for n in 0..random.between(1, 2) {
            subs.insert(format!("m{n}"), metric(random));
        }
    }
    if random.chance(20) {
        let mut nested = json!({"terms": {"field": random.pick(&["k", "st"]), "size": 3}});
        if random.chance(50) {
            nested["aggs"] = json!({"m": metric(random)});
        }
        subs.insert("inner".into(), nested);
    }
    if !subs.is_empty() {
        agg["aggs"] = Value::Object(subs);
    }
    let mut body = json!({"size": 0, "aggs": {"outer": agg}});
    match random.below(8) {
        0 => body["query"] = json!({"term": {"st": 200}}),
        1 => body["query"] = json!({"range": {"n": {"gte": 0, "lt": 60}}}),
        2 => body["query"] = json!({"terms": {"k": ["a", "x-1"]}}),
        _ => {}
    }
    body
}

/// Loads the seeded corpus in three refreshes into a fresh index and returns one line per generated search.
async fn run(prefix: &str, seed: u64) -> Vec<String> {
    let mut random = Random(seed);
    let mut t = Transcript::create(prefix, &mapping()).await;
    for part in 0..3 {
        let mut bulk = String::new();
        for n in 0..50 {
            let id = part * 50 + n;
            writeln!(
                bulk,
                "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{}",
                document(&mut random)
            )
            .unwrap();
        }
        t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    }
    let mut lines = Vec::new();
    for _ in 0..40 {
        let body = search(&mut random);
        let response = t
            .send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
        let shown = response
            .get("aggregations")
            .unwrap_or(&response["error"]["type"]);
        lines.push(format!("{body} => {shown}"));
    }
    t.finish().await;
    lines
}

#[tokio::test]
async fn generated_aggregations_match_opensearch() {
    assert_json_snapshot!(run("gen-aggs", 0x5eed_0011).await);
}

#[tokio::test]
async fn more_generated_aggregations_match_opensearch() {
    assert_json_snapshot!(run("gen-aggs-more", 0x5eed_0012).await);
}
