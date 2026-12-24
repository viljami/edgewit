//! `percolate` (ADR 0238) over several segments, and where Edgewit does not answer as OpenSearch. The compat tests compare
//! the rest (`percolate.rs`, `percolator.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, describe, json_tree, open, query};
use crate::{
    mapping::Mappings,
    routing::hash,
    search::{
        column::Num,
        compile::Context,
        percolate::{Documents, Percolate},
    },
};

/// Saved queries for `k: a` (`1` and `2`) and `k: b` (`3`), each in a segment of its own.
#[fixture]
fn saved() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "q": {"type": "percolator"}, "al": {"type": "alias", "path": "q"}, "k": {"type": "keyword"},
        "t": {"type": "text"}, "o": {"properties": {"q": {"type": "percolator"}}},
        "p": {"type": "nested", "properties": {"q": {"type": "percolator"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, word) in [("1", "a"), ("2", "a"), ("3", "b")] {
        items.put(id, &json!({"q": {"term": {"k": word}}}));
        items.engine.refresh("items").unwrap();
    }
    items
}

/// The hits of `documents`, their ids and slots.
fn found(items: &Items, field: &str, documents: &Value) -> Vec<Value> {
    let query = json!({"percolate": {"field": field, "documents": documents}});
    let result = items.search(&json!({"query": query, "sort": ["_id"]}));
    let hits = result.unwrap().hits.into_iter();
    hits.map(|hit| json!([hit["_id"], hit["fields"]["_percolator_document_slot"]]))
        .collect()
}

#[rstest]
#[case::one(json!([{"k": "a"}]), &[json!(["1", [0]]), json!(["2", [0]])])]
#[case::more(json!([{"k": "b"}, {"k": "a"}, {}, {"k": ["a", "b"]}]), &[json!(["1", [1, 3]]), json!(["2", [1, 3]]), json!(["3", [0, 3]])])]
#[case::none(json!([{"k": "c"}]), &[])]
fn every_segment_is_searched(saved: Items, #[case] documents: Value, #[case] hits: &[Value]) {
    assert_eq!(found(&saved, "q", &documents), hits);
}

#[rstest]
fn a_query_that_changed_is_found_as_it_is_now(saved: Items) {
    saved.put("1", &json!({"q": {"term": {"k": "b"}}}));
    saved.put("2", &json!({}));
    saved.engine.refresh("items").unwrap();
    assert_eq!(found(&saved, "q", &json!([{"k": "a"}])), [] as [Value; 0]);
    assert_eq!(
        found(&saved, "q", &json!([{"k": "b"}])),
        [json!(["1", [0]]), json!(["3", [0]])]
    );
}

#[rstest]
fn an_alias_and_a_field_of_an_object_are_followed(saved: Items) {
    saved.put("4", &json!({"o": {"q": {"match": {"t": "fox"}}}}));
    saved.put("5", &json!({"o.q": {"match": {"t": "tree"}}}));
    saved.engine.refresh("items").unwrap();
    let documents = json!([{"k": "b", "t": "a fox"}, {"t": "a tree"}]);
    assert_eq!(found(&saved, "al", &documents), [json!(["3", [0]])]);
    assert_eq!(
        found(&saved, "o.q", &documents),
        [json!(["4", [0]]), json!(["5", [1]])]
    );
}

/// OpenSearch finds only the queries that it could take words from.
#[rstest]
fn exists_finds_every_saved_query(saved: Items) {
    saved.put("4", &json!({"q": {"match_all": {}}}));
    saved.put("5", &json!({"k": "a"}));
    saved.engine.refresh("items").unwrap();
    let result = saved.search(&json!({"query": {"exists": {"field": "q"}}}));
    assert_eq!(result.unwrap().total, Some((4, true)));
}

#[rstest]
fn an_explanation_names_the_query(saved: Items) {
    let query = json!({"percolate": {"field": "q", "document": {"k": "a"}, "boost": 3}});
    let result = saved.search(&json!({"query": query, "explain": true, "sort": ["_id"]}));
    assert_eq!(
        result.unwrap().hits[0]["_explanation"],
        json!({"value": 1.0, "description": "PercolateQuery", "details": []})
    );
}

/// Queries saved in the objects of a `nested` field are read from the object, and found on it alone.
#[rstest]
fn objects_have_their_own_queries(saved: Items) {
    let query = |word: &str| json!({"q": {"term": {"k": word}}});
    saved.put("4", &json!({"p": [query("a"), query("b")]}));
    saved.put("5", &json!({"p": [query("c")]}));
    saved.engine.refresh("items").unwrap();
    let percolate = json!({"percolate": {"field": "p.q", "document": {"k": "b"}}});
    let nested = json!({"nested": {"path": "p", "query": percolate, "inner_hits": {}}});
    let result = saved.search(&json!({ "query": nested })).unwrap();
    assert_eq!(result.hits.len(), 1);
    let inner = &result.hits[0]["inner_hits"]["p"]["hits"]["hits"];
    assert_eq!(inner[0]["_nested"], json!({"field": "p", "offset": 1}));
    assert_eq!(saved.ids(&json!({ "query": percolate })), [] as [&str; 0]);
}

fn percolate_b() -> Value {
    json!({"percolate": {"field": "q", "document": {"k": "b"}}})
}

#[rstest]
#[case::filter(json!({"bool": {"filter": [percolate_b()]}}), 1)]
#[case::must(json!({"bool": {"must": [percolate_b()]}}), 1)]
#[case::should(json!({"bool": {"should": [percolate_b(), {"match_all": {}}]}}), 1)]
#[case::must_not(json!({"bool": {"must_not": [percolate_b()]}}), 0)]
#[case::best(json!({"dis_max": {"queries": [percolate_b()]}}), 1)]
#[case::constant(json!({"constant_score": {"filter": percolate_b()}}), 1)]
#[case::scored(json!({"function_score": {"query": percolate_b(), "weight": 2}}), 1)]
#[case::raised(json!({"boosting": {"positive": percolate_b(), "negative": {"match_none": {}}, "negative_boost": 0.5}}), 1)]
#[case::lowered(json!({"boosting": {"positive": {"match_all": {}}, "negative": percolate_b(), "negative_boost": 0.5}}), 0)]
fn slots_are_those_of_queries_that_find(saved: Items, #[case] query: Value, #[case] fields: usize) {
    let result = saved.search(&json!({ "query": query })).unwrap();
    let shown = result.hits.iter().filter(|hit| hit["fields"].is_object());
    assert_eq!(shown.count(), fields);
}

#[rstest]
#[case::term(json!({"query": {"term": {"q": "a"}}}), "Percolator fields are not searchable directly, use a percolate query instead")]
#[case::terms(json!({"query": {"terms": {"q": ["a"]}}}), "Percolator fields are not searchable directly, use a percolate query instead")]
#[case::range(json!({"query": {"range": {"q": {"gt": 1}}}}), "failed to create query: Field [q] of type [percolator] does not support range queries")]
#[case::sort(json!({"sort": ["q"]}), "Fielddata is not supported on field [q] of type [percolator]")]
#[case::not_there(json!({"query": {"percolate": {"field": "x", "document": {}}}}), "field [x] does not exist")]
#[case::keyword(json!({"query": {"percolate": {"field": "k", "document": {}}}}), "expected field [k] to be of type [percolator], but is of type [keyword]")]
fn refused(saved: Items, #[case] body: Value, #[case] reason: &str) {
    let error = saved.search(&body).unwrap_err();
    assert_eq!(error.detail.unwrap().cause.unwrap().reason, reason);
}

#[test]
fn it_is_described_by_its_documents() {
    let mappings = Mappings::parse(&json!({"properties": {"q": {"type": "percolator"}}})).unwrap();
    let query = json!({"percolate": {"field": "q", "documents": [{"k": "a"}, {}], "boost": 2}});
    let query = query::parse(&json_tree::parse(&query.to_string()).unwrap()).unwrap();
    assert_eq!(
        describe::describe(&query, &mappings),
        "(PercolateQuery{document_sources={{\"k\":\"a\"}\n{}\n},inner={q}})^2.0"
    );
}

/// A saved query is not read when each document lacks a word that it needs.
#[rstest]
fn a_document_must_have_all_of_the_words(saved: Items) {
    let targets = saved.targets();
    let (meta, shard) = &targets[0];
    let searcher = shard.searcher();
    let ctx = Context::of((meta, shard), &searcher, 0);
    let query = Percolate {
        field: "q".to_owned(),
        name: None,
        documents: vec![
            json!({"k": "a"}).to_string().into(),
            json!({"k": "b", "t": "fox"}).to_string().into(),
        ],
        boost: 1.0,
    };
    let documents = Documents::read(&ctx, &query).unwrap();
    let have = |words: &[&str]| {
        let words = words.iter().map(|word| Num::Int(hash(word).into()));
        documents.have(&words.collect::<Vec<_>>())
    };
    assert!(have(&[]));
    assert!(have(&["k\0a"]));
    assert!(have(&["k\0b", "t\0fox"]));
    assert!(!have(&["k\0a", "t\0fox"]), "in two documents");
    assert!(!have(&["k\0c"]));
}
