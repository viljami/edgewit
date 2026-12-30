//! `hybrid` queries and the search pipelines that join their scores (ADR 0296), and `neural_sparse` queries (ADR 0344), as
//! OpenSearch 3.10.1 with its neural-search plugin answers them.
//! <https://docs.opensearch.org/3.10/query-dsl/compound/hybrid/>
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/neural-sparse/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    refused_definitions::told,
};

/// Edgewit's own tests hold its searches against the same lists.
const HYBRID: &str = include_str!("../../../edgewit-core/src/search/tests/hybrid.json");
const SPARSE: &str = include_str!("../../../edgewit-core/src/search/tests/sparse.json");
/// With `explain`.
const EXPLAINED: &str = include_str!("../../../edgewit-core/src/search/tests/explained.json");

/// `error` with the techniques it ends with in the order of the alphabet: OpenSearch takes them from a set, whose order
/// changes with every start.
fn in_one_order(error: String) -> String {
    const NAMES: &str = "Supported techniques are: ";
    let Some((why, names)) = error.split_once(NAMES) else {
        return error;
    };
    let mut names: Vec<_> = names.split(", ").collect();
    names.sort_unstable();
    format!("{why}{NAMES}{}", names.join(", "))
}

/// `explanation` as the list has it: the score, what it is called and what it is made of, as deep as `depth`. Where a
/// document lies in its shard differs between the two servers.
fn cut(explanation: &Value, depth: usize) -> Value {
    let name = explanation["description"].as_str().unwrap();
    let name = name.split(" in ").next().unwrap();
    let mut shown = vec![
        explanation["value"].clone(),
        name.split(" id ").next().into(),
    ];
    if depth > 1 {
        let details = explanation["details"].as_array().unwrap();
        shown.extend(details.iter().map(|detail| cut(detail, depth - 1)));
    }
    shown.into()
}

/// `answer` as the list has it: hits that are equally good by their ids.
fn shown(answer: &Value, is_sorted: bool) -> Value {
    if let Some(error) = answer.get("error") {
        let shard = error.pointer("/failed_shards/0/reason").map(told);
        let shard = shard.map(|shard| format!(" | {shard}"));
        let error = told(error) + &shard.unwrap_or_default();
        let parts = error.split(" <- ");
        let parts: Vec<_> = parts
            .filter_map(|part| part.split("\n at [Source").next())
            .collect();
        return json!({"error": in_one_order(parts.join(" <- "))});
    }
    let found = &answer["hits"];
    let hits = found["hits"].as_array().unwrap().iter().map(|hit| {
        let mut shown = vec![hit["_id"].clone(), hit["_score"].clone()];
        shown.extend(hit.get("sort").cloned());
        shown.extend(hit.get("_explanation").map(|explanation| {
            let mut told = cut(explanation, 3);
            if told[1].as_str().unwrap().contains("combination of") {
                told[0].take();
            }
            told
        }));
        shown
    });
    let mut hits: Vec<Vec<Value>> = hits.collect();
    if !is_sorted {
        hits.sort_by_key(|hit| hit[0].as_str().unwrap().parse::<u32>().unwrap());
        hits.sort_by(|a, b| b[1].as_f64().unwrap().total_cmp(&a[1].as_f64().unwrap()));
    }
    let mut shown = json!({"total": found["total"], "max_score": found["max_score"], "hits": hits});
    if let Some(aggs) = answer.get("aggregations") {
        let buckets = aggs["k"]["buckets"].as_array().unwrap().iter();
        let buckets = buckets.map(|bucket| json!([bucket["key"], bucket["doc_count"]]));
        shown["aggs"] = buckets.collect();
    }
    shown
}

/// The answer to the search `body`. With `explain`, OpenSearch makes the scores of a `hybrid` comparable twice, and so
/// gives hits other scores: they are taken from the same search without it.
async fn answered(path: &str, body: &Value) -> Value {
    let (_, answer) = call("POST", path, Some(&body.to_string())).await;
    if body.get("explain").is_none() || answer.get("error").is_some() {
        return answer;
    }
    let mut plain = body.clone();
    plain["explain"] = false.into();
    let mut plain = ok("POST", path, Some(&plain.to_string())).await;
    let explained = answer["hits"]["hits"].as_array().unwrap();
    for hit in plain["hits"]["hits"].as_array_mut().unwrap() {
        let same = explained.iter().find(|other| other["_id"] == hit["_id"]);
        hit["_explanation"] = same.unwrap()["_explanation"].clone();
    }
    plain
}

#[rstest]
#[case::hybrid(HYBRID)]
#[case::sparse(SPARSE)]
#[case::explained(EXPLAINED)]
#[tokio::test]
async fn searches_answer_as_listed(#[case] list: &str) {
    let list: Value = serde_json::from_str(list).unwrap();
    let documents = list["documents"].as_array().unwrap().iter().enumerate();
    let lines =
        documents.map(|(id, document)| format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}\n"));
    let lines: String = lines.collect();
    let mut others = Vec::new();
    for shards in [1, 3] {
        let name = unique_name("hybrid");
        let analysis = list.get("analysis").cloned().unwrap_or_else(|| json!({}));
        let settings =
            json!({"number_of_shards": shards, "number_of_replicas": 0, "analysis": analysis});
        let body = json!({"settings": settings, "mappings": list["mappings"]});
        put_index(&name, Some(&body)).await;
        ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
        for case in list["answers"].as_array().unwrap() {
            if case[0] != shards {
                continue;
            }
            let body = &case[1];
            let mut expected = case[2].clone();
            if let Some(error) = case[2]["error"].as_str() {
                expected["error"] = in_one_order(error.to_owned()).into();
            }
            let path = format!("/{name}/_search");
            let answer = answered(&path, body).await;
            let found = shown(&answer, body.get("sort").is_some());
            if found != expected {
                others.push(format!("{shards} {body}\n  {expected}\n  {found}"));
            }
        }
        delete_index_quietly(&name).await;
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// The `filter` of a `hybrid` goes inside of `knn`: the nearest vector is that of the documents it leaves.
#[tokio::test]
async fn a_filter_is_applied_before_the_nearest_are_found() {
    let method = json!({"name": "hnsw", "engine": "lucene", "space_type": "l2"});
    let vector = json!({"type": "knn_vector", "dimension": 2, "method": method});
    let body = json!({
        "settings": {"index.knn": true, "number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"v": vector, "k": {"type": "keyword"}}}
    });
    let name = unique_name("hybrid-knn");
    put_index(&name, Some(&body)).await;
    let documents = [
        (1, "a", [0.0, 0.0]),
        (2, "b", [1.0, 0.0]),
        (3, "b", [3.0, 0.0]),
    ];
    let line = |(id, k, v)| {
        let document = json!({"k": k, "v": v});
        format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}\n")
    };
    let lines: String = documents.map(line).concat();
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    let nearest =
        |filter: Value| json!({"knn": {"v": {"vector": [0.0, 0.0], "k": 1, "filter": filter}}});
    let filter = json!({"term": {"k": "b"}});
    let far = json!({"ids": {"values": ["1", "3"]}});
    for (queries, found) in [
        (
            json!([{"knn": {"v": {"vector": [0.0, 0.0], "k": 1}}}]),
            ["2"],
        ),
        (json!([nearest(far)]), ["3"]),
    ] {
        let hybrid = json!({"hybrid": {"queries": queries, "filter": filter}});
        let pipeline = json!({"phase_results_processors": [{"normalization-processor": {}}]});
        let body = json!({"query": hybrid, "search_pipeline": pipeline}).to_string();
        let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
        let hits = answer["hits"]["hits"].as_array().unwrap().iter();
        let ids: Vec<&str> = hits.map(|hit| hit["_id"].as_str().unwrap()).collect();
        assert_eq!(ids, found, "{answer}");
    }
    delete_index_quietly(&name).await;
}

/// `_explain` says what each query of a `hybrid` makes of a document.
#[tokio::test]
async fn a_document_is_explained_by_every_query() {
    let list: Value = serde_json::from_str(EXPLAINED).unwrap();
    let name = unique_name("hybrid-explain");
    let settings = json!({"number_of_shards": 1, "number_of_replicas": 0});
    let body = json!({"settings": settings, "mappings": list["mappings"]});
    put_index(&name, Some(&body)).await;
    let documents = list["documents"].as_array().unwrap().iter().enumerate();
    let lines: Vec<String> = documents
        .map(|(id, document)| format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}\n"))
        .collect();
    let lines = lines.concat();
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    let queries = json!([{"match": {"m": "red"}}, {"term": {"n": 4}}, {"match_none": {}}]);
    let body = json!({"query": {"hybrid": {"queries": queries}}}).to_string();
    let mut told = Vec::new();
    for id in ["0", "4", "2"] {
        let answer = ok("GET", &format!("/{name}/_explain/{id}"), Some(&body)).await;
        told.push(json!([answer["matched"], cut(&answer["explanation"], 2)]));
    }
    delete_index_quietly(&name).await;
    let none = json!([0.0, "User requested \"match_none\" query."]);
    let (word, number) = (
        json!([0.0, "no matching term"]),
        json!([0.0, "n:[4 TO 4] doesn't match"]),
    );
    assert_eq!(
        told,
        [
            json!([
                true,
                [
                    0.244_998_395_442_962_65,
                    "combined score of:",
                    [0.244_998_4, "weight(m:red"],
                    number,
                    none
                ]
            ]),
            json!([
                true,
                [1.0, "combined score of:", word, [1.0, "n:[4 TO 4]"], none]
            ]),
            json!([false, [0.0, "no matching clause", word, number, none]]),
        ]
    );
}
