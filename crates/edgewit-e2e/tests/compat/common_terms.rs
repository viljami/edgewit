//! The deprecated `common` query (ADR 0507). Its scores for queries made at random are in the core's own tests.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/common/>

use std::fmt::Write;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
    intervals::found,
    rescore::levels,
};

const TEXTS: [&str; 6] = [
    "the quick brown fox and the lazy dog",
    "the dog and the cat",
    "the lazy fox",
    "a quick fox and the bird",
    "the end and the beginning",
    "the bird",
];

async fn documents() -> String {
    let index = unique_name("common-terms");
    let properties = json!({
        "t": {"type": "text"}, "e": {"type": "text", "analyzer": "english"}, "k": {"type": "keyword"},
        "al": {"type": "alias", "path": "t"}, "i": {"type": "integer"},
    });
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": properties}});
    put_index(&index, Some(&body)).await;
    let mut lines = String::new();
    for (id, text) in TEXTS.into_iter().enumerate() {
        let document = json!({"t": text, "e": text, "k": text, "i": id});
        writeln!(
            lines,
            "{}\n{document}",
            json!({"index": {"_id": id.to_string()}})
        )
        .unwrap();
    }
    ok(
        "POST",
        &format!("/{index}/_bulk?refresh=true"),
        Some(&lines),
    )
    .await;
    index
}

fn common(field: &str, text: &str, more: &Value) -> Value {
    let mut options = json!({"query": text, "cutoff_frequency": 0.5});
    for (name, value) in more.as_object().unwrap() {
        options[name] = value.clone();
    }
    json!({"common": {field: options}})
}

#[tokio::test]
async fn rare_words_choose_the_documents() {
    let index = documents().await;
    let mut all = Map::new();
    for query in [
        common("t", "the quick and lazy", &json!({})),
        common(
            "t",
            "the quick and lazy",
            &json!({"low_freq_operator": "and"}),
        ),
        common(
            "t",
            "the quick and lazy bird",
            &json!({"minimum_should_match": 2}),
        ),
        common(
            "t",
            "the quick and lazy",
            &json!({"minimum_should_match": {"low_freq": "50%", "high_freq": 2}}),
        ),
        common("t", "the and", &json!({})),
        common(
            "t",
            "the and",
            &json!({"high_freq_operator": "or", "minimum_should_match": {"high_freq": 1}}),
        ),
        common("t", "the quick", &json!({"cutoff_frequency": 4})),
        common("e", "the foxes and birds", &json!({"boost": 2})),
        common("t", "THE Quick", &json!({"analyzer": "whitespace"})),
        common("al", "the fox", &json!({})),
        common("k", "the bird", &json!({})),
        common("i", "1 2", &json!({})),
        json!({"common": {"t": "the quick"}}),
        json!({"bool": {"must_not": [common("t", "the quick", &json!({}))]}}),
        json!({"common": {"t": {"query": "the", "analyzer": "no"}}}),
        json!({"common": {"t": {"query": "the", "x": 1}}}),
        json!({"common": {"t": "a", "k": "b"}}),
    ] {
        all.insert(query.to_string(), found(&index, &query).await);
    }
    assert_json_snapshot!("common_terms_found", all);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn it_is_explained_and_marked() {
    let index = documents().await;
    let mut all = Vec::new();
    for query in [
        common("t", "the quick and lazy", &json!({"boost": 2})),
        common("t", "the and", &json!({})),
        common("t", "lazy", &json!({})),
    ] {
        let highlight = json!({"fields": {
            "t": {}, "e": {"type": "plain", "require_field_match": false},
        }});
        let body = json!({"query": query, "highlight": highlight, "explain": true, "size": 1, "profile": true});
        let answer = ok(
            "POST",
            &format!("/{index}/_search"),
            Some(&body.to_string()),
        )
        .await;
        let hit = &answer["hits"]["hits"][0];
        let checked = format!("/{index}/_validate/query?explain=true");
        let checked = ok("POST", &checked, Some(&json!({"query": query}).to_string())).await;
        let ran = &answer["profile"]["shards"][0]["searches"][0]["query"][0];
        all.push(json!({
            "id": hit["_id"], "marked": hit["highlight"], "explanation": levels(&hit["_explanation"]),
            "shown": checked["explanations"][0]["explanation"], "ran": [ran["type"], ran["description"]],
        }));
    }
    assert_json_snapshot!("common_terms_explained", all);
    delete_index_quietly(&index).await;
}
