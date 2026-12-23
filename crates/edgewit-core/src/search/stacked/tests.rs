//! What the words of a query become when some share a place, and the documents they find: `tests/found.json` has queries
//! chosen by hand and at random, with what OpenSearch 3.10.1 answered. More are in the compat tests (`stacked_words.rs`).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    engine::Engine,
    json_tree,
    search::{
        Filters,
        describe::describe,
        explain::explain,
        query::{self, Query},
        request, search,
    },
    shard::Change,
};

const TEXTS: [&str; 9] = [
    "fast train to ny",
    "the quick train to new york",
    "new trains in york",
    "big apple pie and quick coffee",
    "wi fi in the big apple",
    "new york new york to ny",
    "york is new",
    "pie",
    "ny the fast",
];

/// An index whose document `n` has the text `TEXTS[n]` in each field, but for `u`, which every other one has.
pub fn index(dir: &TempDir) -> Engine {
    let analysis = json!({"filter": {"flat": {"type": "synonym", "synonyms": ["ny, new york", "fast, quick"]}, "graph": {"type": "synonym_graph", "synonyms": ["ny, new york, big apple pie", "fast, quick"]}, "parts": {"type": "word_delimiter_graph", "catenate_all": true}, "pairs": {"type": "shingle"}, "few": {"type": "stop", "stopwords": ["the"]}, "folds": {"type": "asciifolding", "preserve_original": true}}, "analyzer": {"flat": {"tokenizer": "whitespace", "filter": ["flat"]}, "graph": {"tokenizer": "whitespace", "filter": ["graph"]}, "graph_stop": {"tokenizer": "whitespace", "filter": ["graph", "few"]}, "parts": {"tokenizer": "whitespace", "filter": ["parts"]}, "pairs": {"tokenizer": "whitespace", "filter": ["pairs"]}, "stopped": {"tokenizer": "whitespace", "filter": ["few"]}, "folded": {"tokenizer": "whitespace", "filter": ["lowercase", "folds"]}}});
    let mappings = json!({"properties": {"t": {"type": "text"}, "u": {"type": "text"}, "p": {"type": "text", "analyzer": "pairs"}, "k": {"type": "keyword"}, "q": {"type": "text", "search_quote_analyzer": "graph"}}});
    let body = json!({"settings": {"analysis": analysis}, "mappings": mappings});
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let created = CreateBody::parse(body.to_string().as_bytes()).unwrap();
    let mut meta = IndexMeta::new("i").unwrap();
    (meta.settings, meta.mappings) = (created.settings, created.mappings);
    engine.create_index(&meta).unwrap();
    for (id, text) in TEXTS.iter().enumerate() {
        let other = if id % 2 == 1 { text } else { "x" };
        let source = json!({"t": text, "u": other, "p": text, "k": text, "q": text});
        let (_, shard) = engine.index_for("i", &id.to_string()).unwrap();
        let source = source.to_string();
        shard
            .write(&id.to_string(), |_| Ok(Change::Index(source)))
            .unwrap();
    }
    engine.refresh("i").unwrap();
    engine
}

pub fn parsed(query: &Value) -> Query {
    query::parse(&json_tree::parse(&query.to_string()).unwrap()).unwrap()
}

/// `id:score` and the highlighted text for each hit of `query`, or `! ` and an error's reason.
fn found(engine: &Engine, query: &Value) -> String {
    let highlight = json!({"pre_tags": "<", "post_tags": ">", "fields": {"t": {}}});
    let body = json!({"query": query, "size": 20, "highlight": highlight});
    let node = json_tree::parse(&body.to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let hits = match search(&engine.targets("i").unwrap(), &request) {
        Ok(found) => found.hits,
        Err(error) => {
            let cause = error.detail.and_then(|detail| detail.cause).unwrap();
            return format!("! {}", cause.reason);
        }
    };
    let shown = |hit: &Value| {
        let (id, score) = (
            hit["_id"].as_str().unwrap(),
            hit["_score"].as_f64().unwrap(),
        );
        let (meta, shard) = engine.index_for("i", id).unwrap();
        let (_, explained) = explain(&meta, &shard, &parsed(query), &Filters::default(), id)
            .unwrap()
            .unwrap();
        let explained = explained["value"].as_f64().unwrap();
        assert!(
            (score - explained).abs() < 1e-4,
            "{query}: {score}, explained as {explained}"
        );
        let text = hit["highlight"]["t"][0].as_str();
        let text = text.map(|text| format!(" {text}")).unwrap_or_default();
        format!("{id}:{score:.4}{text}")
    };
    let mut hits: Vec<String> = hits.iter().map(shown).collect();
    hits.sort();
    hits.join("; ")
}

/// A query, what [`found`] shows, and the query as Lucene shows it when it is one of the `match` family.
#[derive(Deserialize)]
struct Case(Value, String, #[serde(default)] Option<String>);

#[test]
fn queries_find_what_opensearch_finds() {
    let dir = tempfile::tempdir().unwrap();
    let engine = index(&dir);
    let mappings = &engine.targets("i").unwrap()[0].0.mappings;
    let cases: Vec<Case> = serde_json::from_str(include_str!("tests/found.json")).unwrap();
    for Case(query, hits, shown) in cases {
        assert_eq!(found(&engine, &query), hits, "{query}");
        if let Some(shown) = shown {
            assert_eq!(describe(&parsed(&query), mappings), shown, "{query}");
        }
    }
}

/// The best document of many is found though its blocks have few of the first word.
#[test]
fn the_best_of_many_documents_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let engine = index(&dir);
    let (_, shard) = engine.index_for("i", "0").unwrap();
    for id in 0..1000 {
        let text = if id == 700 {
            "quick quick quick"
        } else {
            "fast car on a road"
        };
        let source = json!({"t": text}).to_string();
        shard
            .write(&format!("m{id}"), |_| Ok(Change::Index(source)))
            .unwrap();
    }
    engine.refresh("i").unwrap();
    let query =
        json!({"query": {"match": {"t": {"query": "fast", "analyzer": "flat"}}}, "size": 1});
    let node = json_tree::parse(&query.to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();

    let found = search(&engine.targets("i").unwrap(), &request).unwrap();

    assert_eq!(found.hits[0]["_id"], "m700");
}
