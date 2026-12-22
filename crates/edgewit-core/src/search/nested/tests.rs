//! What a `nested` query must hold that a comparison with OpenSearch does not show: more objects than are read at a
//! time, deleted documents, and hidden fields.

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    restrict::{Restriction, Restrictions, apply},
    search::{self, request},
    shard::Change,
};

struct Index {
    _dir: tempfile::TempDir,
    engine: Engine,
}

/// An index of `docs`, whose `c` holds `nested` objects.
fn index(docs: &[Value]) -> Index {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "long"},
        "c": {"type": "nested", "properties": {
            "k": {"type": "keyword"}, "p": {"type": "long"}, "x": {"type": "text"},
        }},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    for (id, doc) in docs.iter().enumerate() {
        let id = id.to_string();
        let (_, shard) = engine.index_for("a", &id).unwrap();
        let source = doc.to_string();
        shard.write(&id, |_| Ok(Change::Index(source))).unwrap();
    }
    engine.refresh("a").unwrap();
    Index { _dir: dir, engine }
}

impl Index {
    fn search(&self, body: &Value, restriction: Restriction) -> search::SearchResult {
        let (targets, filters) = self.engine.search_targets("a").unwrap();
        let restrictions = Restrictions::from([("a".to_owned(), restriction)]);
        let (targets, filters) = apply(targets, filters, &restrictions);
        let node = json_tree::parse(&body.to_string()).unwrap();
        let mut parsed = request::search(Some(&node), None, None).unwrap();
        parsed.filters = filters;
        search::search(&targets, &parsed).unwrap()
    }

    /// The ids of the documents with an object that matches `query`.
    fn found(&self, query: &Value, restriction: Restriction) -> Vec<String> {
        let body = json!({"query": {"nested": {"path": "c", "query": query}}});
        let hits = self.search(&body, restriction).hits;
        hits.iter()
            .map(|hit| hit["_id"].as_str().unwrap().to_owned())
            .collect()
    }
}

/// Documents of 9,000 objects, so that a batch of objects ends between them.
fn large() -> Index {
    let docs: Vec<Value> = (0..6)
        .map(|n| {
            let objects: Vec<Value> = (0..9000)
                .map(|p| json!({"k": if p == n * 1000 { "a" } else { "b" }, "p": p}))
                .collect();
            json!({"n": n, "c": objects})
        })
        .collect();
    index(&docs)
}

#[test]
fn objects_are_found_in_every_batch() {
    let query =
        json!({"bool": {"must": [{"term": {"c.k": "a"}}, {"range": {"c.p": {"gte": 2000}}}]}});

    assert_eq!(
        large().found(&query, Restriction::default()),
        ["2", "3", "4", "5"]
    );
}

#[test]
fn text_scores_alike_whether_few_or_many_objects_are_read() {
    let docs: Vec<Value> = (0..50)
        .map(|n| json!({"n": n, "c": [{"x": "fox"}, {"x": "dog ".repeat(n % 3 + 1)}]}))
        .collect();
    let index = index(&docs);
    let nested = |query: Value| json!({"nested": {"path": "c", "query": query}});
    let score = |query: Value| {
        let hits = index
            .search(&json!({"query": query}), Restriction::default())
            .hits;
        hits[0]["_score"].clone()
    };

    let alone = score(nested(json!({"match": {"c.x": "dog"}})));
    let filtered = score(json!({"bool": {
        "must": [nested(json!({"match": {"c.x": "dog"}}))], "filter": [{"term": {"n": 2}}],
    }}));

    assert_eq!(alone, filtered, "the statistics are those of every object");
}

#[test]
fn deleted_documents_have_no_objects() {
    let index = index(&[json!({"c": {"k": "a"}}), json!({"c": {"k": "a"}})]);
    let (_, shard) = index.engine.index_for("a", "0").unwrap();
    shard.write("0", |_| Ok(Change::Delete)).unwrap();
    index.engine.refresh("a").unwrap();
    let query = json!({"bool": {"must_not": [{"term": {"c.k": "b"}}]}});

    assert_eq!(index.found(&query, Restriction::default()), ["1"]);
}

#[rstest]
#[case::found_by_the_hidden_field(json!({"term": {"c.k": "secret"}}), &[])]
#[case::missing_it(json!({"bool": {"must_not": [{"exists": {"field": "c.k"}}]}}), &["0"])]
#[case::found_by_another(json!({"term": {"c.p": 1}}), &["0"])]
fn a_hidden_field_is_in_no_object(#[case] query: Value, #[case] ids: &[&str]) {
    let index = index(&[json!({"c": [{"k": "secret", "p": 1}]})]);
    let hidden = Restriction::new(Vec::new(), &[vec!["~c.k".to_owned()]]);

    assert_eq!(index.found(&query, hidden), ids);
}
