//! Generated full-text queries: a fixed pseudo-random corpus and a fixed pseudo-random set of queries per family,
//! checked hit by hit and score by score. Hand-written cases name the behaviors; these catch the combinations nobody
//! thought to write (an analyzer with a boost with `minimum_should_match`, a nested `bool` with an empty clause).
//!
//! Each snapshot line is one query, its `hits.total` and every hit as `id:score`, sorted by id. The generator is
//! seeded, so the corpus, the queries and therefore the snapshots are the same on every run and every server.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

const WORDS: [&str; 24] = [
    "the", "quick", "brown", "fox", "jumps", "over", "lazy", "dog", "cat", "mouse", "house",
    "tree", "green", "red", "blue", "sky", "sun", "moon", "star", "river", "stone", "THE", "QUICK",
    "BROWN",
];

const FIELDS: [&str; 4] = ["t", "s", "w", "m"];

/// Xorshift64: small, deterministic and good enough to pick words.
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(n).unwrap()).unwrap()
    }

    /// True `percent` times in a hundred.
    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    pub fn between(&mut self, low: usize, high: usize) -> usize {
        low + self.below(high - low + 1)
    }

    pub fn pick<T: Clone>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())].clone()
    }

    pub fn sentence(&mut self, low: usize, high: usize) -> String {
        let n = self.between(low, high);
        (0..n)
            .map(|_| self.pick(&WORDS))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn mapping() -> Value {
    json!({"mappings": {"properties": {
        "t": {"type": "text"},
        "s": {"type": "text", "analyzer": "stop"},
        "w": {"type": "text", "analyzer": "whitespace", "fields": {"raw": {"type": "keyword"}}},
        "m": {"type": "text"},
    }}})
}

fn documents(random: &mut Random) -> Vec<Value> {
    (0..100)
        .map(|_| {
            let mut doc = serde_json::Map::new();
            if random.chance(90) {
                doc.insert("t".into(), random.sentence(1, 30).into());
            }
            if random.chance(70) {
                doc.insert("s".into(), random.sentence(1, 12).into());
            }
            if random.chance(60) {
                doc.insert("w".into(), random.sentence(1, 4).into());
            }
            if random.chance(50) {
                let values: Vec<String> = (0..random.between(1, 3))
                    .map(|_| random.sentence(0, 5))
                    .collect();
                doc.insert("m".into(), values.into());
            }
            Value::Object(doc)
        })
        .collect()
}

fn match_query(random: &mut Random) -> Value {
    let field = random.pick(&FIELDS);
    let query = random.sentence(1, 4);
    match random.below(10) {
        0..=3 => json!({"match": {field: query}}),
        4 | 5 => json!({"match": {field: {"query": query, "operator": "and"}}}),
        6 | 7 => {
            let minimum = random.pick(&[
                json!("2"),
                json!("50%"),
                json!("-1"),
                json!("75%"),
                json!(1),
            ]);
            json!({"match": {field: {"query": query, "minimum_should_match": minimum}}})
        }
        _ => json!({"match": {field: {"query": query, "boost": random.pick(&[0.5, 2.0, 3.7])}}}),
    }
}

fn phrase_query(random: &mut Random) -> Value {
    let field = random.pick(&FIELDS);
    let query = random.sentence(1, 3);
    match random.below(3) {
        0 => json!({"match_phrase": {field: query}}),
        1 => json!({"match_phrase": {field: {"query": query, "slop": random.between(1, 3)}}}),
        _ => json!({"match_phrase": {field: {"query": query, "boost": 2}}}),
    }
}

fn multi_match_query(random: &mut Random) -> Value {
    let mut fields: Vec<String> = FIELDS
        .iter()
        .filter(|_| random.chance(60))
        .map(ToString::to_string)
        .collect();
    if fields.is_empty() {
        fields.push("t".into());
    }
    if random.chance(30) {
        fields[0].push_str("^2");
    }
    let mut body = json!({"query": random.sentence(1, 3), "fields": fields});
    let kind = random.pick(&["best_fields", "most_fields", "phrase"]);
    body["type"] = kind.into();
    if kind == "best_fields" && random.chance(50) {
        body["tie_breaker"] = json!(0.3);
    }
    if kind != "phrase" && random.chance(30) {
        body["operator"] = "and".into();
    }
    json!({"multi_match": body})
}

fn leaf(random: &mut Random) -> Value {
    match random.below(20) {
        0..=7 => json!({"match": {random.pick(&FIELDS): random.sentence(1, 3)}}),
        8..=10 => json!({"term": {"w": random.pick(&WORDS)}}),
        11 => json!({"term": {"w.raw": random.pick(&WORDS)}}),
        12..=14 => json!({"exists": {"field": random.pick(&FIELDS)}}),
        15 | 16 => json!({"match_phrase": {"t": random.sentence(2, 2)}}),
        _ => bool_query(random, 0),
    }
}

/// A `bool` with each clause kind present some of the time (`should` most often, so that many queries still match);
/// `depth` 1 lets its leaves be `bool`s again.
fn bool_query(random: &mut Random, depth: usize) -> Value {
    let mut clauses = serde_json::Map::new();
    for (occur, percent) in [
        ("must", 40),
        ("filter", 30),
        ("should", 70),
        ("must_not", 30),
    ] {
        if random.chance(percent) {
            let items: Vec<Value> = (0..random.between(1, 3))
                .map(|_| {
                    if depth > 0 {
                        leaf(random)
                    } else {
                        json!({"match": {"t": random.sentence(1, 2)}})
                    }
                })
                .collect();
            clauses.insert(occur.into(), items.into());
        }
    }
    if clauses.contains_key("should") && random.chance(30) {
        clauses.insert(
            "minimum_should_match".into(),
            random.pick(&[json!(1), json!(2), json!("50%")]),
        );
    }
    if random.chance(15) {
        clauses.insert("boost".into(), random.pick(&[json!(2), json!(0.5)]));
    }
    json!({"bool": clauses})
}

/// A `bool` whose `match` clauses on `t` share a few words, so that Lucene's rewrite finds the same clause twice: in
/// `filter` and `should`, twice in `should` or `must`, all `should` clauses required, or a conjunction to inline.
fn overlapping_bool_query(random: &mut Random) -> Value {
    const SHARED: [&str; 6] = ["the", "quick", "fox", "dog", "sky", "river"];
    let clause = |random: &mut Random| {
        let words = |random: &mut Random, n: usize| {
            (0..n)
                .map(|_| random.pick(&SHARED))
                .collect::<Vec<_>>()
                .join(" ")
        };
        match random.below(20) {
            0..=9 => json!({"match": {"t": words(random, 1)}}),
            10..=13 => json!({"match": {"t": words(random, 2)}}),
            14..=16 => json!({"match": {"t": {"query": words(random, 2), "operator": "and"}}}),
            _ => json!({"match": {"t": {"query": words(random, 2), "minimum_should_match": 2}}}),
        }
    };
    let mut clauses = serde_json::Map::new();
    for (occur, percent) in [("must", 50), ("filter", 50), ("should", 85)] {
        if random.chance(percent) {
            let items: Vec<Value> = (0..random.between(1, 3)).map(|_| clause(random)).collect();
            clauses.insert(occur.into(), items.into());
        }
    }
    if clauses.contains_key("should") && random.chance(25) {
        clauses.insert(
            "minimum_should_match".into(),
            random.pick(&[json!(1), json!(2)]),
        );
    }
    json!({"bool": clauses})
}

/// A `bool` whose clauses are `bool`s of one clause, which Lucene replaces by that clause, or of a few `must` clauses,
/// which it inlines.
fn wrapped_bool_query(random: &mut Random) -> Value {
    fn wrapped(random: &mut Random, depth: usize) -> Value {
        const SHARED: [&str; 6] = ["the", "quick", "fox", "dog", "sky", "river"];
        match random.below(10) {
            0..=4 if depth > 0 => {
                let occur = random.pick(&["must", "should"]);
                json!({"bool": {occur: [wrapped(random, depth - 1)]}})
            }
            5 | 6 if depth > 0 => {
                json!({"bool": {"must": [wrapped(random, depth - 1), wrapped(random, 0)]}})
            }
            _ => json!({"match": {"t": random.pick(&SHARED)}}),
        }
    }
    let mut clauses = serde_json::Map::new();
    for (occur, percent) in [("must", 70), ("filter", 30), ("should", 70)] {
        if random.chance(percent) {
            let count = random.between(1, 3);
            let items: Vec<Value> = (0..count).map(|_| wrapped(random, 2)).collect();
            clauses.insert(occur.into(), items.into());
        }
    }
    json!({"bool": clauses})
}

/// A `bool` of `bool`s with every clause kind, over a few words that repeat, with boosts and minimums at each level:
/// inner ones that nothing can match, of only `filter` or `must_not` clauses, and boosted ones of one clause. Depth 3
/// is the outermost, always a `bool`.
fn deep_bool_query(random: &mut Random, depth: usize) -> Value {
    const SHARED: [&str; 6] = ["the", "quick", "fox", "dog", "sky", "river"];
    if depth == 0 || depth < 3 && random.chance(55) {
        let words: Vec<&str> = (0..random.between(1, 3))
            .map(|_| random.pick(&SHARED))
            .collect();
        let mut body = json!({"query": words.join(" ")});
        if random.chance(20) {
            body["minimum_should_match"] = random.pick(&[json!(2), json!("50%"), json!(3)]);
        }
        if random.chance(25) {
            body["boost"] = random.pick(&[json!(3), json!(1.7)]);
        }
        return json!({"match": {"t": body}});
    }
    let mut clauses = serde_json::Map::new();
    for (occur, percent) in [
        ("must", 45),
        ("filter", 35),
        ("should", 60),
        ("must_not", 15),
    ] {
        if random.chance(percent) {
            let items: Vec<Value> = (0..random.between(1, 3))
                .map(|_| deep_bool_query(random, depth - 1))
                .collect();
            clauses.insert(occur.into(), items.into());
        }
    }
    if clauses.is_empty() {
        return deep_bool_query(random, 0);
    }
    if random.chance(20) {
        let minimum = random.pick(&[json!(1), json!(2)]);
        clauses.insert("minimum_should_match".into(), minimum);
    }
    if random.chance(20) {
        clauses.insert("boost".into(), random.pick(&[json!(1.7), json!(0.3)]));
    }
    json!({"bool": clauses})
}

/// Loads the seeded corpus into a fresh index, runs 40 queries from `generate`, each in a body with the fields of
/// `window` (`size`, `track_total_hits`), and returns one line per query.
async fn run(
    prefix: &str,
    seed: u64,
    generate: fn(&mut Random) -> Value,
    window: &Value,
) -> Vec<String> {
    let mut random = Random(seed);
    let mut t = Transcript::create(prefix, &mapping()).await;
    let mut bulk = String::new();
    for (id, doc) in documents(&mut random).iter().enumerate() {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    let mut lines = Vec::new();
    for _ in 0..40 {
        let query = generate(&mut random);
        let mut body = window.clone();
        body["query"] = query.clone();
        let response = t
            .send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
        lines.push(format!("{query} => {}", summary(&response)));
    }
    t.finish().await;
    lines
}

/// `hits.total` and the hits as `id:score` sorted by id, or the error type.
fn summary(response: &Value) -> String {
    let Some(hits) = response["hits"]["hits"].as_array() else {
        return format!("error {}", response["error"]["type"]);
    };
    let mut pairs: Vec<(u64, String)> = hits
        .iter()
        .map(|hit| {
            (
                hit["_id"].as_str().unwrap().parse().unwrap(),
                hit["_score"].to_string(),
            )
        })
        .collect();
    pairs.sort();
    let pairs: Vec<String> = pairs
        .into_iter()
        .map(|(id, score)| format!("{id}:{score}"))
        .collect();
    format!(
        "{} hits: {}",
        response["hits"]["total"]["value"],
        pairs.join(" ")
    )
}

#[tokio::test]
async fn generated_match_queries_score_like_opensearch() {
    assert_json_snapshot!(run("gen-match", 0x5eed_0001, match_query, &all()).await);
}

#[tokio::test]
async fn generated_phrase_queries_score_like_opensearch() {
    assert_json_snapshot!(run("gen-phrase", 0x5eed_0002, phrase_query, &all()).await);
}

#[tokio::test]
async fn generated_multi_match_queries_score_like_opensearch() {
    assert_json_snapshot!(run("gen-multi", 0x5eed_0003, multi_match_query, &all()).await);
}

#[tokio::test]
async fn generated_bool_queries_score_like_opensearch() {
    assert_json_snapshot!(
        run(
            "gen-bool",
            0x5eed_0004,
            |random| bool_query(random, 1),
            &all()
        )
        .await
    );
}

/// Lucene's `BooleanQuery.rewrite` moves and merges clauses before it scores, which changes which sums are rounded to
/// `f32`: scores differ by an ulp where Edgewit does not do the same.
#[tokio::test]
async fn generated_overlapping_bool_queries_score_like_opensearch() {
    assert_json_snapshot!(
        run(
            "gen-bool-overlap",
            0x5eed_0007,
            overlapping_bool_query,
            &all()
        )
        .await
    );
}

#[tokio::test]
async fn generated_wrapped_bool_queries_score_like_opensearch() {
    assert_json_snapshot!(run("gen-bool-wrap", 0x5eed_0017, wrapped_bool_query, &all()).await);
}

#[tokio::test]
async fn generated_deep_bool_queries_score_like_opensearch() {
    assert_json_snapshot!(
        run(
            "gen-bool-deep",
            0x5eed_0027,
            |random| deep_bool_query(random, 3),
            &all()
        )
        .await
    );
}

/// Every hit.
fn all() -> Value {
    json!({"size": 100})
}

/// The best three hits, with the count exact only up to five: the search may skip matches that cannot be among them.
fn best_three() -> Value {
    json!({"size": 3, "track_total_hits": 5})
}

#[tokio::test]
async fn generated_match_queries_keep_the_best_hits_once_counting_stops() {
    assert_json_snapshot!(run("gen-match-top", 0x5eed_0005, match_query, &best_three()).await);
}

#[tokio::test]
async fn generated_bool_queries_keep_the_best_hits_once_counting_stops() {
    assert_json_snapshot!(
        run(
            "gen-bool-top",
            0x5eed_0006,
            |random| bool_query(random, 1),
            &best_three()
        )
        .await
    );
}
