//! Painless scripts in the definitions of an index and among the rules of a query, as OpenSearch 3.10.1 runs them: they weigh
//! words, choose among the words of a text, and among the places of `intervals`. Each line of the `.jsonl` files is one of
//! them. ADR 0494 has what Edgewit answers otherwise.
//! <https://docs.opensearch.org/3.10/im-plugin/similarity/>

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    script_searches::brief,
    script_updates::line,
};

/// Adds `texts` to `index` in their order, with the ids 1, 2, ….
async fn filled(index: &str, texts: &[&str]) {
    let mut bulk = String::new();
    for (at, text) in texts.iter().enumerate() {
        let doc = json!({"t": text, "u": text});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{}\"}}}}\n{doc}", at + 1).unwrap();
    }
    ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
}

async fn searched(index: &str, body: &Value) -> String {
    let path = format!("/{index}/_search");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    line((status, brief(&answer)))
}

/// The scores of a similarity whose formula is a script, for a word unless the line has a query of its own.
#[tokio::test]
async fn a_script_is_a_similarity() {
    let index = unique_name("script-similarity");
    let texts = [
        "a b c",
        "a a b",
        "a",
        "b b b b c",
        "a x x x x x x x x",
        "c a",
    ];
    let mut answers = Vec::new();
    for given in include_str!("definition_scripts/similarities.jsonl").lines() {
        let wanted: Value = serde_json::from_str(given).unwrap();
        let body = json!({
            "settings": {
                "number_of_shards": 1, "number_of_replicas": 0,
                "similarity": {"s": wanted["similarity"]},
            },
            "mappings": {"properties": {
                "t": {"type": "text", "similarity": "s"}, "u": {"type": "text"},
            }},
        });
        let (status, answer) = call("PUT", &format!("/{index}"), Some(&body.to_string())).await;
        let shown = if status.is_success() {
            filled(&index, &texts).await;
            let any = json!({"match": {"t": "a"}});
            let query = wanted.get("query").unwrap_or(&any);
            let explain = wanted.get("explain").is_some();
            let search = json!({"_source": false, "explain": explain, "query": query});
            searched(&index, &search).await
        } else {
            line((status, answer))
        };
        delete_index_quietly(&index).await;
        answers.push(format!("{given}\n  {}", shown.replace(&index, "INDEX")));
    }
    insta::assert_snapshot!("a_script_is_a_similarity", answers.join("\n"));
}

/// The words, each with its position, the places where it starts and ends, its type and how many positions it takes.
fn words(answer: &Value) -> Option<Value> {
    let words = answer["tokens"].as_array()?.iter().map(|word| {
        json!([
            word["token"],
            word["position"],
            word["start_offset"],
            word["end_offset"],
            word["type"],
            word["positionLength"],
        ])
    });
    Some(words.collect())
}

/// `_analyze` with filters that a script decides on.
#[tokio::test]
async fn a_script_chooses_words() {
    let mut answers = Vec::new();
    for given in include_str!("definition_scripts/token_filters.jsonl").lines() {
        let (status, answer) = call("POST", "/_analyze", Some(given)).await;
        let shown = words(&answer).unwrap_or(answer);
        answers.push(format!("{given}\n  {}", line((status, shown))));
    }
    insta::assert_snapshot!("a_script_chooses_words", answers.join("\n"));
}

/// The same filters in the analyzer of an index, and what a document is answered whose text a script fails for.
#[tokio::test]
async fn a_script_chooses_words_of_documents() {
    let index = unique_name("script-filters");
    let mut answers = Vec::new();
    for given in include_str!("definition_scripts/index_filters.jsonl").lines() {
        let wanted: Value = serde_json::from_str(given).unwrap();
        let analyzer = json!({"tokenizer": "standard", "filter": wanted["chain"]});
        let body = json!({
            "settings": {
                "number_of_shards": 1, "number_of_replicas": 0,
                "analysis": {"analyzer": {"x": analyzer}, "filter": wanted["filter"]},
            },
            "mappings": {"properties": {"t": {"type": "text", "analyzer": "x"}}},
        });
        let mut shown = given.to_owned();
        let (status, answer) = call("PUT", &format!("/{index}"), Some(&body.to_string())).await;
        if !status.is_success() {
            write!(shown, "\n  {}", line((status, answer))).unwrap();
            answers.push(shown.replace(&index, "INDEX"));
            continue;
        }
        for (at, text) in wanted["texts"].as_array().unwrap().iter().enumerate() {
            let path = format!("/{index}/_doc/{at}?refresh=true");
            let doc = json!({"t": text}).to_string();
            let (status, answer) = call("PUT", &path, Some(&doc)).await;
            let told = answer.get("error").unwrap_or(&answer["result"]);
            write!(shown, "\n  {}", line((status, told.clone()))).unwrap();
            let body = json!({"analyzer": "x", "text": text}).to_string();
            let (status, answer) = call("POST", &format!("/{index}/_analyze"), Some(&body)).await;
            let told = words(&answer).unwrap_or(answer);
            write!(shown, "\n  {}", line((status, told))).unwrap();
        }
        delete_index_quietly(&index).await;
        answers.push(shown.replace(&index, "INDEX"));
    }
    insta::assert_snapshot!("a_script_chooses_words_of_documents", answers.join("\n"));
}

/// The `script` filter of the rules of `intervals`.
#[tokio::test]
async fn a_script_chooses_places() {
    let (index, stored) = (
        unique_name("script-intervals"),
        unique_name("script-places"),
    );
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"t": {"type": "text"}}},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    let texts = ["a b", "a x b", "x x a b", "b x x a", "a x x x b a b", "b a"];
    filled(&index, &texts).await;
    let script = json!({"script": {"lang": "painless", "source": "interval.start == 2"}});
    let path = format!("/_scripts/{stored}");
    ok("PUT", &path, Some(&script.to_string())).await;
    let mut answers = Vec::new();
    for given in include_str!("definition_scripts/intervals.jsonl").lines() {
        let rule: Value = serde_json::from_str(&given.replace("STORED", &stored)).unwrap();
        let search = json!({"_source": false, "query": {"intervals": {"t": rule}}});
        let shown = searched(&index, &search).await.replace(&index, "INDEX");
        answers.push(format!("{given}\n  {shown}"));
    }
    let _ = call("DELETE", &path, None).await;
    delete_index_quietly(&index).await;
    insta::assert_snapshot!("a_script_chooses_places", answers.join("\n"));
}
