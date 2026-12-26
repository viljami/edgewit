//! Where a search, a scroll, `top_hits`, `inner_hits` and `collapse` show scores and `sort` values when `_score` is
//! among the sort keys.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/>

use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Edgewit's own tests hold its searches against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/search/tests/score_sorts.json");

/// The parts of an answer that the list has.
fn shown(answer: &Value) -> Value {
    const KEPT: [&str; 14] = [
        "hits",
        "max_score",
        "_id",
        "_score",
        "sort",
        "aggregations",
        "h",
        "k",
        "buckets",
        "key",
        "inner_hits",
        "n",
        "g",
        "a",
    ];
    match answer {
        Value::Object(fields) => fields
            .iter()
            .filter(|(name, _)| KEPT.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), shown(value)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(values) => values.iter().map(shown).collect(),
        value => value.clone(),
    }
}

#[rstest]
#[case::one_shard(1)]
#[case::three_shards(3)]
#[tokio::test]
async fn searches_answer_as_listed(#[case] shards: u64) {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let documents = list["documents"].as_array().unwrap().iter().enumerate();
    let line = |(id, document): (usize, &Value)| {
        let mut action = json!({"index": {"_id": id.to_string()}});
        if document["j"].is_object() {
            action["index"]["routing"] = "1".into();
        }
        format!("{action}\n{document}\n")
    };
    let lines: String = documents.map(line).collect();
    let name = unique_name("score-sorts");
    let settings = json!({"number_of_shards": shards, "number_of_replicas": 0});
    let body = json!({"settings": settings, "mappings": list["mappings"]});
    put_index(&name, Some(&body)).await;
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    let mut others = Vec::new();
    for case in list["answers"].as_array().unwrap() {
        if case[0] != shards {
            continue;
        }
        let path = format!("/{name}/_search{}", case[1].as_str().unwrap());
        let (_, answer) = call("POST", &path, Some(&case[2].to_string())).await;
        if let Some(id) = answer["_scroll_id"].as_str() {
            let body = json!({"scroll_id": id}).to_string();
            ok("DELETE", "/_search/scroll", Some(&body)).await;
        }
        let found = match answer.pointer("/error/root_cause/0/reason") {
            Some(reason) => json!({"error": reason}),
            None => shown(&answer),
        };
        if found != case[3] {
            others.push(format!("{} {}\n  {}\n  {found}", case[1], case[2], case[3]));
        }
    }
    delete_index_quietly(&name).await;
    assert!(others.is_empty(), "{}", others.join("\n"));
}
