use serde_json::{Value, json};

use crate::search::{
    Filters,
    explain::explain,
    stacked::tests::{index, parsed},
};

/// The first levels of what `_explain` says about document `id`, or that it does not match.
fn explained(phrase: &str, id: &str) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let engine = index(&dir);
    let (meta, shard) = engine.index_for("i", id).unwrap();
    let query = json!({"match_phrase": {"t": {"query": phrase, "analyzer": "graph", "boost": 2}}});
    let explained = explain(&meta, &shard, &parsed(&query), &Filters::new(), id);
    let (matches, tree) = explained.unwrap().unwrap();
    let mut lines = vec![matches.to_string()];
    add(&tree, 0, &mut lines);
    lines
}

fn add(part: &Value, depth: usize, lines: &mut Vec<String>) {
    let value = part["value"].as_f64().unwrap();
    let description = part["description"].as_str().unwrap();
    // The number of a document in a segment differs between runs.
    let description = description.replace(|c: char| c.is_ascii_digit(), "");
    lines.push(format!("{}{value:.4} {description}", " ".repeat(depth)));
    for part in part["details"].as_array().unwrap() {
        if depth < 3 && !description.contains("idf, computed") {
            add(part, depth + 1, lines);
        }
    }
}

/// As OpenSearch 3.10.1 explains it, but for the numbers in descriptions.
#[test]
fn the_score_of_a_phrase_with_ways_is_explained() {
    let expected = [
        "true",
        "8.9822 weight(spanOr([spanNear([t:new, t:york], , true), spanNear([t:big, t:apple, t:pie], , true), t:ny]) in ) [PerFieldSimilarity], result of:",
        " 8.9822 score(freq=.), computed as boost * idf * tf from:",
        "  2.0000 boost",
        "  6.8057 idf, sum of:",
        "   1.3863 idf, computed as log( + (N - n + .) / (n + .)) from:",
        "   1.3863 idf, computed as log( + (N - n + .) / (n + .)) from:",
        "   0.7985 idf, computed as log( + (N - n + .) / (n + .)) from:",
        "   1.0498 idf, computed as log( + (N - n + .) / (n + .)) from:",
        "   1.3863 idf, computed as log( + (N - n + .) / (n + .)) from:",
        "   0.7985 idf, computed as log( + (N - n + .) / (n + .)) from:",
        "  0.6599 tf, computed as freq / (freq + k * ( - b + b * dl / avgdl)) from:",
        "   3.0000 phraseFreq=.",
        "   1.2000 k, term saturation parameter",
        "   0.7500 b, length normalization parameter",
        "   6.0000 dl, length of field",
        "   4.3333 avgdl, average length of field",
    ];

    assert_eq!(explained("ny", "5"), expected);
}

#[test]
fn a_document_without_the_phrase_does_not_match() {
    let lines = explained("to ny", "7");

    assert_eq!(lines[0], "false");
    assert!(lines[1].contains("doesn't match id"), "{lines:?}");
}
