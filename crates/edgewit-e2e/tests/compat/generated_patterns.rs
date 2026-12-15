//! Generated wildcard and prefix searches: a fixed pseudo-random corpus of 3000 request lines in one refresh, and a
//! fixed pseudo-random set of patterns over it. Common patterns match most documents, so Edgewit reads them from the
//! keyword column instead of the postings; rare ones still go through the postings. These catch the combinations
//! nobody wrote: a leading or trailing `*`, `?`, both cases, a document with several values or none, a filter, a
//! sort, `from`, and a count that stops early.
//!
//! Each snapshot line is one search body, `hits.total`, and the hit ids in the order they came.
//! <https://docs.opensearch.org/3.10/query-dsl/term/wildcard/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{generated::Random, transcript::Transcript};

const METHODS: [&str; 4] = ["GET", "GET", "POST", "HEAD"];
const PATHS: [&str; 6] = ["/img/a", "/img/B", "/docs/x", "/api/v1", "/Shop/c", "/"];
const KINDS: [&str; 5] = [".gif", ".GIF", ".html", ".json", ""];
const PATTERNS: [&str; 16] = [
    "*.gif HTTP/1.0",
    "*.gif*",
    "*img*",
    "GET /img/*",
    "*HTTP/1.?",
    "?ET *",
    "*/v1/*",
    "*.GIF*",
    "POST*",
    "*",
    "*1.1",
    "HEAD /?*",
    "*sHoP*",
    "*nothing*",
    "GET /docs/x7.html HTTP/1.0",
    "*7*",
];

fn mapping() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"dynamic": "strict", "properties": {
            "line": {"type": "keyword"},
            "st": {"type": "integer"},
        }},
    })
}

fn line(random: &mut Random) -> String {
    format!(
        "{} {}{}{} HTTP/1.{}",
        random.pick(&METHODS),
        random.pick(&PATHS),
        random.below(10),
        random.pick(&KINDS),
        random.below(2),
    )
}

fn document(random: &mut Random) -> Value {
    let mut doc = Map::new();
    if random.chance(5) {
        doc.insert("line".into(), json!([line(random), line(random)]));
    } else if random.chance(95) {
        doc.insert("line".into(), line(random).into());
    }
    doc.insert("st".into(), random.pick(&[200, 304, 404]).into());
    Value::Object(doc)
}

fn search(random: &mut Random) -> Value {
    let pattern = random.pick(&PATTERNS);
    let mut query = if random.chance(20) {
        let prefix: String = pattern
            .chars()
            .take_while(|c| *c != '*' && *c != '?')
            .collect();
        json!({"prefix": {"line": prefix}})
    } else {
        json!({"wildcard": {"line": pattern}})
    };
    if random.chance(20) {
        let kind = if query.get("prefix").is_some() {
            "prefix"
        } else {
            "wildcard"
        };
        let value = query[kind]["line"].take();
        query = json!({kind: {"line": {"value": value, "case_insensitive": true}}});
    }
    if random.chance(25) {
        query = json!({"bool": {"must": [query], "filter": [{"term": {"st": 404}}]}});
    }
    let mut body = json!({"query": query, "size": random.pick(&[1, 5, 20]), "_source": false});
    if random.chance(25) {
        body["sort"] = json!([{"st": random.pick(&["asc", "desc"])}]);
    }
    if random.chance(20) {
        body["from"] = json!(random.pick(&[3, 11]));
    }
    match random.below(4) {
        0 => body["track_total_hits"] = json!(true),
        1 => body["track_total_hits"] = json!(50),
        _ => {}
    }
    body
}

/// `hits.total` and the hit ids, in order, or the error type.
fn summary(response: &Value) -> String {
    let Some(hits) = response["hits"]["hits"].as_array() else {
        return format!("error {}", response["error"]["type"]);
    };
    let ids: Vec<&str> = hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    format!("{} {}", response["hits"]["total"], ids.join(" "))
}

/// Loads the seeded corpus in one refresh into a fresh index and returns one line per search: every pattern once,
/// then the generated searches.
async fn run(prefix: &str, seed: u64) -> Vec<String> {
    let mut random = Random(seed);
    let mut t = Transcript::create(prefix, &mapping()).await;
    let mut bulk = String::new();
    for id in 0..3_000 {
        let doc = document(&mut random);
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    let fixed = PATTERNS.map(|pattern| {
        json!({"query": {"wildcard": {"line": pattern}}, "size": 10, "_source": false, "track_total_hits": true})
    });
    let generated = std::iter::repeat_with(|| search(&mut random)).take(40);
    let mut lines = Vec::new();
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
async fn generated_patterns_match_opensearch() {
    assert_json_snapshot!(run("gen-patterns", 0x5eed_0031).await);
}
