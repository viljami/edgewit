//! `fuzziness` on the full-text queries: each word of the text finds the terms within its edits, as the `fuzzy` query
//! finds them, on `match`, `multi_match` and `match_bool_prefix`.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match/#fuzziness>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    full_text::{search_each, searchable},
    generated::Random,
    transcript::Transcript,
};

/// Sends `queries` to the documents of `full_text` and gives every answer.
async fn answers(prefix: &str, queries: Vec<Value>) -> Value {
    let mut t = searchable(prefix).await;
    let bodies: Vec<Value> = queries
        .into_iter()
        .map(|query| json!({"query": query}))
        .collect();
    search_each(&mut t, &bodies).await;
    serde_json::to_value(t.finish().await).unwrap()
}

#[tokio::test]
async fn match_finds_words_within_their_edits() {
    let queries = vec![
        json!({"match": {"body": {"query": "foxs layz", "fuzziness": "AUTO"}}}),
        json!({"match": {"body": {"query": "foxs layz", "fuzziness": "auto:5,9"}}}),
        json!({"match": {"body": {"query": "foxs layz", "fuzziness": 3, "operator": "and"}}}),
        json!({"match": {"body": {"query": "foxs layz dgo", "fuzziness": 1, "minimum_should_match": 2}}}),
        json!({"match": {"body": {"query": "Foxs foxs", "fuzziness": 1, "boost": 2}}}),
        json!({"match": {"body": {"query": "dgo", "fuzziness": 1, "fuzzy_transpositions": false}}}),
        json!({"match": {"body": {"query": "layz", "fuzziness": 1, "prefix_length": 3}}}),
        json!({"match": {"body": {"query": "layz", "fuzziness": 2, "prefix_length": 9}}}),
        json!({"match": {"body": {"query": "foxs", "fuzziness": 2, "max_expansions": 1}}}),
        json!({"match": {"body": {"query": "", "fuzziness": 2}}}),
        json!({"match": {"title.raw": {"query": "lazy dogs", "fuzziness": 1}}}),
        json!({"match": {"title.raw": {"query": "lazy dogs", "fuzziness": 1, "boost": 3}}}),
        json!({"match": {"nope": {"query": "fox", "fuzziness": 1}}}),
        json!({"match": {"n": {"query": 1, "fuzziness": 1, "lenient": true}}}),
        json!({"bool": {
            "should": [{"match": {"body": {"query": "foxs layz", "fuzziness": 1}}}, {"match": {"body": "dog"}}],
        }}),
    ];
    assert_json_snapshot!(answers("match-fuzziness", queries).await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn multi_match_finds_words_within_their_edits() {
    let queries = vec![
        json!({"multi_match": {"query": "foxs layz", "fields": ["title^2", "body"], "fuzziness": 1}}),
        json!({"multi_match": {"query": "foxs layz", "fields": ["title", "body"], "fuzziness": "AUTO", "type": "most_fields"}}),
        json!({"multi_match": {
            "query": "foxs layz", "fields": ["title", "body"], "fuzziness": 2, "prefix_length": 1, "max_expansions": 1,
            "fuzzy_transpositions": false, "tie_breaker": 0.3,
        }}),
        json!({"multi_match": {"query": "foxs", "fields": ["body", "n"], "fuzziness": 1, "lenient": true}}),
        json!({"multi_match": {"query": "foxs", "fields": ["body", "title.raw"], "fuzziness": 1, "operator": "and"}}),
    ];
    assert_json_snapshot!(answers("multi-match-fuzziness", queries).await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn match_bool_prefix_finds_words_and_the_start_of_the_last() {
    let queries = vec![
        json!({"match_bool_prefix": {"body": "lazy do"}}),
        json!({"match_bool_prefix": {"body": "LAZY fox DO"}}),
        json!({"match_bool_prefix": {"body": "do"}}),
        json!({"match_bool_prefix": {"body": ""}}),
        json!({"match_bool_prefix": {"body": {"query": "lazy do", "operator": "and", "boost": 2}}}),
        json!({"match_bool_prefix": {"body": {"query": "lazy fox do", "minimum_should_match": 2}}}),
        json!({"match_bool_prefix": {"body": {"query": "layz do", "fuzziness": 1}}}),
        json!({"match_bool_prefix": {"body": {
            "query": "layz do", "fuzziness": "AUTO", "prefix_length": 1, "max_expansions": 1,
            "fuzzy_transpositions": false,
        }}}),
        json!({"match_bool_prefix": {"body": {"query": "LAZY DO", "analyzer": "whitespace"}}}),
        json!({"match_bool_prefix": {"title.raw": "Lazy d"}}),
        json!({"match_bool_prefix": {"title.raw": {"query": "lazy dogs", "fuzziness": 1}}}),
        json!({"match_bool_prefix": {"n": 1}}),
        json!({"match_bool_prefix": {"nope": "fox"}}),
        json!({"bool": {"should": [{"match_bool_prefix": {"body": "lazy do"}}, {"match": {"body": "fox"}}]}}),
    ];
    assert_json_snapshot!(answers("match-bool-prefix", queries).await, { "[].body.took" => "[took]" });
}

/// The error of each of `queries`.
async fn errors(prefix: &str, queries: Vec<Value>) -> Vec<Value> {
    let mut t = searchable(prefix).await;
    let mut errors = Vec::new();
    for query in queries {
        let body = json!({"query": query}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        errors.push(json!({"query": query, "error": answer["error"]["root_cause"][0], "status": answer["status"]}));
    }
    t.finish().await;
    errors
}

#[tokio::test]
async fn full_text_queries_refuse_a_malformed_fuzziness() {
    let on_match = |params: Value| {
        let mut body = json!({"query": "fox"});
        for (name, value) in params.as_object().unwrap() {
            body[name] = value.clone();
        }
        json!({"match": {"body": body}})
    };
    let queries = vec![
        on_match(json!({"fuzziness": "AUTO:5,3"})),
        on_match(json!({"fuzziness": "AUTO:-1,3"})),
        on_match(json!({"fuzziness": "AUTO:3"})),
        on_match(json!({"fuzziness": "AUTO:3,x"})),
        on_match(json!({"fuzziness": "x"})),
        on_match(json!({"fuzziness": "NaN"})),
        on_match(json!({"fuzziness": -1})),
        on_match(json!({"fuzziness": true})),
        on_match(json!({"fuzziness": null})),
        on_match(json!({"fuzziness": [1]})),
        on_match(json!({"prefix_length": -1})),
        on_match(json!({"prefix_length": "x"})),
        on_match(json!({"max_expansions": 0})),
        on_match(json!({"fuzzy_transpositions": "x"})),
        json!({"match": {"n": {"query": 1, "fuzziness": 1}}}),
        json!({"fuzzy": {"body": {"value": "fox", "fuzziness": "AUTO:5,3"}}}),
        json!({"multi_match": {"query": "fox", "fields": ["body"], "fuzziness": "x"}}),
        json!({"multi_match": {"query": "fox", "fields": ["body"], "prefix_length": -1}}),
        json!({"multi_match": {"query": "fox", "fields": ["body"], "max_expansions": 0}}),
        json!({"multi_match": {"query": "fox", "fields": ["body"], "type": "phrase", "fuzziness": 1}}),
        json!({"match_bool_prefix": {"body": {"query": "fox", "fuzziness": "AUTO:5,3"}}}),
    ];
    assert_json_snapshot!(errors("fuzziness-errors", queries).await, {
        "[].error.index" => "[index]", "[].error.index_uuid" => "[index_uuid]",
    });
}

#[tokio::test]
async fn match_bool_prefix_refuses_bad_queries() {
    let queries = vec![
        json!({"match_bool_prefix": {}}),
        json!({"match_bool_prefix": "fox"}),
        json!({"match_bool_prefix": {"body": {}}}),
        json!({"match_bool_prefix": {"body": {"query": null}}}),
        json!({"match_bool_prefix": {"body": "x", "title": "y"}}),
        json!({"match_bool_prefix": {"body": {"query": "x", "lenient": true}}}),
        json!({"match_bool_prefix": {"body": {"query": "x", "slop": 1}}}),
        json!({"match_bool_prefix": {"body": {"query": "x", "prefix_length": -1}}}),
        json!({"match_bool_prefix": {"body": {"query": "x", "max_expansions": 0}}}),
        json!({"match_bool_prefix": {"body": {"query": "x", "analyzer": "nope"}}}),
        json!({"match_bool_prefix": {"n": "x"}}),
    ];
    assert_json_snapshot!(errors("bool-prefix-errors", queries).await, {
        "[].error.index" => "[index]", "[].error.index_uuid" => "[index_uuid]",
    });
}

/// The letters of the words, one row per word. Few letters put many words near each other, and words of different rows
/// are never near: Lucene scores a term that two words of one query find with the document frequency of either, by a hash
/// that changes with every start.
const LETTERS: [[char; 4]; 4] = [
    ['a', 'b', 'c', 'é'],
    ['e', 'f', 'g', 'h'],
    ['i', 'j', 'k', 'l'],
    ['m', 'n', 'o', 'p'],
];

/// A word of `row` with one or two letters added, dropped, changed or swapped.
fn misspelled(words: &[Vec<String>], row: usize, random: &mut Random) -> String {
    let word = random.pick(&words[row]);
    let mut letters: Vec<char> = word.chars().collect();
    for _ in 0..random.between(1, 2) {
        let at = random.below(letters.len());
        match random.below(4) {
            0 => letters.insert(at, random.pick(&LETTERS[row])),
            1 if letters.len() > 1 => drop(letters.remove(at)),
            2 if at > 0 => letters.swap(at - 1, at),
            _ => letters[at] = random.pick(&LETTERS[row]),
        }
    }
    letters.into_iter().collect()
}

/// An index of 200 documents over 300 words of `shortest` to 8 letters, and the words by row.
async fn vocabulary(
    prefix: &str,
    shortest: usize,
    random: &mut Random,
) -> (Transcript, Vec<Vec<String>>) {
    let mapping = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"t": {"type": "text"}, "k": {"type": "keyword"}}},
    });
    let mut t = Transcript::create(prefix, &mapping).await;
    let rows: Vec<Vec<String>> = LETTERS
        .iter()
        .map(|letters| {
            let mut word = || {
                (0..random.between(shortest, 8))
                    .map(|_| random.pick(letters))
                    .collect()
            };
            (0..75).map(|_| word()).collect()
        })
        .collect();
    let words = rows.concat();
    let mut bulk = String::new();
    for id in 0..200 {
        let mut text: Vec<String> = (0..random.below(6)).map(|_| random.pick(&words)).collect();
        // Every word is in some document.
        text.extend(words.iter().skip(id).step_by(200).cloned());
        let doc = json!({"t": text.join(" "), "k": text});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    (t, rows)
}

/// The first hits of `query` in order, with their scores to five decimals, and how many there are.
async fn hits(t: &mut Transcript, query: &Value) -> String {
    let body = json!({"query": query, "size": 5, "_source": false}).to_string();
    let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
    let mut line = answer["hits"]["total"]["value"].to_string();
    for hit in answer["hits"]["hits"].as_array().unwrap() {
        let (id, score) = (
            hit["_id"].as_str().unwrap(),
            hit["_score"].as_f64().unwrap(),
        );
        write!(line, " {id}:{score:.5}").unwrap();
    }
    line
}

#[tokio::test]
async fn generated_misspellings_find_the_same_documents() {
    let mut random = Random(0x5eed_0f22);
    let (mut t, words) = vocabulary("gen-fuzziness", 1, &mut random).await;
    let mut lines = Vec::new();
    for _ in 0..60 {
        let row = random.below(4);
        let query = misspelled(&words, row, &mut random);
        let mut found = Vec::new();
        for fuzziness in [
            json!("AUTO"),
            json!("AUTO:2,5"),
            json!(0),
            json!(1),
            json!(2),
        ] {
            for options in [
                json!({}),
                json!({"prefix_length": 1}),
                json!({"fuzzy_transpositions": false}),
                json!({"max_expansions": 1}),
            ] {
                let mut params = options;
                params["query"] = query.as_str().into();
                params["fuzziness"] = fuzziness.clone();
                found.push(hits(&mut t, &json!({"match": {"t": params}})).await);
            }
        }
        lines.push(format!("{query} => {}", found.join(" | ")));
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn generated_fuzzy_queries_score_the_same() {
    let mut random = Random(0x5eed_0f23);
    let (mut t, words) = vocabulary("gen-fuzzy-scores", 3, &mut random).await;
    let mut lines = Vec::new();
    for _ in 0..80 {
        let text: Vec<String> = (0..random.between(1, 3))
            .map(|row| misspelled(&words, row, &mut random))
            .collect();
        let mut params = json!({
            "query": text.join(" "),
            "fuzziness": random.pick(&[json!("AUTO"), json!(1), json!(2)]),
            "max_expansions": random.pick(&[1, 3, 50]),
            "prefix_length": random.pick(&[0, 0, 1]),
        });
        match random.below(4) {
            0 => params["operator"] = json!("and"),
            1 => params["minimum_should_match"] = json!(2),
            _ => {}
        }
        if random.chance(25) {
            params["boost"] = json!(1.5);
        }
        let mut query = match random.below(3) {
            0 => json!({"match": {"t": params}}),
            1 => json!({"match_bool_prefix": {"t": params}}),
            _ => {
                params["fields"] = json!(["t^2", "k"]);
                params["type"] = json!(random.pick(&["best_fields", "most_fields"]));
                json!({"multi_match": params})
            }
        };
        if random.chance(30) {
            query = json!({"bool": {"should": [query, {"match": {"t": random.pick(&words[3])}}]}});
        }
        lines.push(format!("{query} => {}", hits(&mut t, &query).await));
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}

/// Each word of a fuzzy `match` counts as many clauses as terms it finds.
#[tokio::test]
async fn expansions_count_as_clauses() {
    let mut random = Random(0x5eed_0f24);
    let (mut t, words) = vocabulary("fuzzy-clauses", 1, &mut random).await;
    let mut lines = Vec::new();
    for (count, max_expansions) in [(20, 50), (60, 50), (120, 50), (120, 8), (300, 3), (300, 50)] {
        let text = words.concat()[..count].join(" ");
        for kind in ["match", "match_bool_prefix"] {
            let query = json!({kind: {"t": {"query": text, "fuzziness": 2, "max_expansions": max_expansions}}});
            let body = json!({"query": query, "size": 0}).to_string();
            let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
            lines.push(json!([
                kind,
                count,
                max_expansions,
                answer["status"],
                answer["error"]["root_cause"]
            ]));
        }
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}
