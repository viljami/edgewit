use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    search::{partial, request},
    shard::Change,
};

const SHARDS: u32 = 4;

/// Twelve texts of different lengths over four shards.
fn texts(dir: &std::path::Path) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 64 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("texts").unwrap();
    meta.settings.number_of_shards = SHARDS;
    meta.mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "text"},
        "u": {"type": "text"},
        "k": {"type": "keyword"},
        "flag": {"type": "boolean"},
        "parts": {"type": "nested", "properties": {"t": {"type": "text"}}}
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    for id in 0..12_usize {
        let source = json!({
            "t": format!("fox {}", "over the lazy dog ".repeat(id % 4)),
            "u": if id % 5 == 0 { "fox fox den" } else { "den" },
            "k": if id % 3 == 0 { "fox" } else { "fix" },
            "flag": if id % 4 == 0 { json!([true, false]) } else { json!(id % 3 == 0) },
            "parts": [{"t": "fox den"}, {"t": "den ".repeat(1 + id % 3)}],
        });
        let (_, shard) = engine.index_for("texts", &id.to_string()).unwrap();
        let source = source.to_string();
        shard
            .write(&id.to_string(), |_| Ok(Change::Index(source)))
            .unwrap();
    }
    engine.refresh("texts").unwrap();
    engine
}

fn asking(body: &Value) -> request::SearchRequest {
    let body = json_tree::parse(&body.to_string()).unwrap();
    let mut request = request::search(Some(&body), None, Some(20)).unwrap();
    request.dfs = true;
    request
}

/// Each hit's id and score, best first.
fn scores(targets: &[&[Target]], request: &request::SearchRequest) -> Vec<(String, f64)> {
    let mut partials = Vec::new();
    for node in targets {
        partials.extend(partial::shard_phase(node, request).unwrap().0);
    }
    let metas = targets[0][..1].iter();
    let metas = metas.map(|(meta, _)| (meta.name.clone(), meta.clone()));
    let result = partial::reduce(partials, &metas.collect(), request).unwrap();
    let hits = result.hits.iter();
    hits.map(|hit| {
        let id = hit["_id"].as_str().unwrap().to_owned();
        (id, hit["_score"].as_f64().unwrap())
    })
    .collect()
}

#[rstest]
#[case::words(json!({"query": {"match": {"t": "fox dog"}}}))]
#[case::phrase(json!({"query": {"match_phrase": {"t": "lazy dog"}}}))]
#[case::fuzzy(json!({"query": {"fuzzy": {"t": "fax"}}}))]
#[case::fuzzy_keyword(json!({"query": {"fuzzy": {"k": "fax"}}}))]
#[case::flag(json!({"query": {"term": {"flag": true}}}))]
#[case::cross_fields(json!({"query": {"multi_match": {
    "query": "fox dog", "fields": ["t", "u"], "type": "cross_fields"
}}}))]
#[case::nested(json!({"query": {"nested": {"path": "parts", "query": {"match": {"parts.t": "fox"}}}}}))]
#[case::rescored(json!({
    "query": {"match": {"t": "fox"}},
    "rescore": {"window_size": 20, "query": {"rescore_query": {"match": {"u": "den"}}}}
}))]
fn two_nodes_score_with_their_sums_as_one(#[case] body: Value) {
    let dir = tempfile::tempdir().unwrap();
    let engine = texts(dir.path());
    let targets = engine.targets("texts").unwrap();
    assert_eq!(targets.len(), SHARDS as usize);
    let (first, second) = targets.split_at(1);
    let mut request = asking(&body);

    let one = scores(&[&targets], &request);
    let apart = scores(&[first, second], &request);
    let mut sums = of(first, &request).unwrap();
    sums.add(of(second, &request).unwrap());
    request.statistics = Some(Arc::new(sums));
    let two = scores(&[first, second], &request);

    assert!(!one.is_empty());
    assert_ne!(one, apart, "each node on its own should score differently");
    assert_eq!(one, two);
}

#[test]
fn a_query_that_does_not_compile_is_refused_when_it_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    let engine = texts(dir.path());
    let targets = engine.targets("texts").unwrap();
    let body = json!({"query": {"nested": {"path": "gone", "query": {"match_all": {}}}}});

    let refused = of(&targets, &asking(&body)).unwrap_err();

    assert!(
        format!("{refused:?}").contains("under path [gone]"),
        "{refused:?}"
    );
}
