//! `suggest`: other spellings of the words of a text, from the words of an index.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/did-you-mean/>

mod completion;
mod part_of_a_search;
mod phrase;
mod phrase_options;
mod term;

use std::fmt::Write;

use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

const TEXTS: [&str; 14] = [
    "noble prize winner",
    "nobel prize for physics",
    "the nobel prize",
    "xorr the god jewel",
    "american football team",
    "football is american",
    "amsterdam americas",
    "warning lights warned",
    "nobel laureate noble cause",
    "the quick brown fox jumps",
    "quick brown foxes jumped over lazy dogs",
    "prize prices price prized",
    "straße naïve café 𝒳𝒴𝒵𝒲",
    "Winter winters",
];

/// An index of `shards` shards with a document for each of [`TEXTS`]: the text `t` as words, as shingles with and
/// without single words, backwards and with synonyms; its first word `k`; and its number `n`.
async fn index(shards: u32) -> String {
    let index = unique_name("suggested");
    let of =
        |filters: &[&str]| json!({"type": "custom", "tokenizer": "standard", "filter": filters});
    let analysis = json!({
        "filter": {
            "pairs": {"type": "shingle", "min_shingle_size": 2, "max_shingle_size": 3},
            "only_pairs": {"type": "shingle", "max_shingle_size": 2, "output_unigrams": false},
            "same": {"type": "synonym", "synonyms": ["fast, quick", "award, prize"]},
        },
        "analyzer": {
            "pairs": of(&["lowercase", "pairs"]),
            "only_pairs": of(&["lowercase", "only_pairs"]),
            "backwards": of(&["lowercase", "reverse"]),
            "same": of(&["lowercase", "same"]),
        },
        "normalizer": {"lower": {"type": "custom", "filter": ["lowercase"]}},
    });
    let body = json!({
        "settings": {"number_of_shards": shards, "number_of_replicas": 0, "analysis": analysis},
        "mappings": {"properties": {
            "t": {"type": "text", "fields": {
                "pairs": {"type": "text", "analyzer": "pairs"},
                "only_pairs": {"type": "text", "analyzer": "only_pairs"},
                "backwards": {"type": "text", "analyzer": "backwards"},
                "same": {"type": "text", "search_analyzer": "same"},
            }},
            "k": {"type": "keyword"},
            "low": {"type": "keyword", "normalizer": "lower"},
            "n": {"type": "integer"},
            "o": {"properties": {"inner": {"type": "text"}}},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    add(&index, &TEXTS, 0).await;
    let path = format!("/{index}/_forcemerge?max_num_segments=1");
    let (status, answer) = call("POST", &path, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    index
}

/// Adds a document for each of `texts`, numbered from `from`, and shows them to searches.
async fn add(index: &str, texts: &[&str], from: usize) {
    let mut bulk = String::new();
    for (i, text) in texts.iter().enumerate() {
        let first = text.split(' ').next();
        let doc = json!({"t": text, "k": first, "low": first, "n": i});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{}\"}}}}\n{doc}", from + i).unwrap();
    }
    let path = format!("/{index}/_bulk?refresh=true");
    let (status, answer) = call("POST", &path, Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["errors"], false, "{answer}");
}

/// The error of an answer, or what it suggests: for each text its place, and the other texts with what is said of them.
fn shown(status: StatusCode, answer: &Value) -> Value {
    let error = &answer["error"];
    if !error.is_null() {
        let cause = if error["type"] == "search_phase_execution_exception" {
            &error["caused_by"]
        } else {
            error
        };
        return json!([
            status.as_u16(),
            cause["type"],
            cause["reason"],
            error["type"]
        ]);
    }
    let mut out = Map::new();
    for (name, entries) in answer["suggest"].as_object().into_iter().flatten() {
        let entries = entries.as_array().into_iter().flatten().map(|entry| {
            let options = entry["options"].as_array().into_iter().flatten();
            let options: Vec<String> = options.map(option).collect();
            let place = format!("{}+{} {}", entry["offset"], entry["length"], entry["text"]);
            json!([place, options])
        });
        out.insert(name.clone(), entries.collect());
    }
    Value::Object(out)
}

/// A suggested text and all that is said of it, on one line.
fn option(option: &Value) -> String {
    let fields = option.as_object().unwrap();
    let values: Vec<String> = fields
        .iter()
        .map(|(name, value)| match name.as_str() {
            "text" | "score" => value.to_string(),
            _ => format!("{name} {value}"),
        })
        .collect();
    values.join(", ")
}

/// What each of `suggestions`, a `suggest` object, gives on `index`.
async fn suggested(index: &str, suggestions: Vec<(&str, Value)>) -> Value {
    let mut all = Map::new();
    for (name, suggest) in suggestions {
        let body = json!({"suggest": suggest}).to_string();
        let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        all.insert(name.to_owned(), shown(status, &answer));
    }
    Value::Object(all)
}

/// What each of `suggestions` gives on a new index of `shards` shards.
async fn on_a_new_index(shards: u32, suggestions: Vec<(&str, Value)>) -> Value {
    let index = index(shards).await;
    let all = suggested(&index, suggestions).await;
    delete_index_quietly(&index).await;
    all
}
