//! What a `nested` query must hold that a comparison with OpenSearch does not show: more objects than are read at a
//! time, deleted documents, and hidden fields.

use std::{fmt::Write as _, sync::Arc};

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    restrict::{Restriction, Restrictions, apply},
    search::{self, nested::Nesting, request},
    shard::Change,
};

mod by_object;
mod columns;
mod functions;
mod inside;
mod patterns;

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
        "n": {"type": "long"}, "x": {"type": "text"}, "p": {"type": "long"},
        "c": {"type": "nested", "properties": {
            "k": {"type": "keyword"}, "p": {"type": "long"}, "x": {"type": "text"},
            "once": {"type": "text", "index_options": "docs"}, "counted": {"type": "text", "index_options": "freqs"},
            "d": {"type": "date"}, "g": {"type": "geo_point"},
            "in": {"type": "nested", "properties": {
                "k": {"type": "keyword"}, "p": {"type": "long"}, "x": {"type": "text"},
                "once": {"type": "text", "index_options": "docs"},
                "last": {"type": "nested", "properties": {"p": {"type": "long"}}},
            }},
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

    /// The hits of `body`, each its id and the offsets of its inner hits.
    fn hits(&self, body: &Value) -> String {
        let mut line = String::new();
        for hit in self.search(body, Restriction::default()).hits {
            write!(line, "{}:", hit["_id"].as_str().unwrap()).unwrap();
            for inner in hit["inner_hits"]["c"]["hits"]["hits"].as_array().unwrap() {
                write!(line, " {}", inner["_nested"]["offset"]).unwrap();
            }
            line.push('\n');
        }
        line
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
    let body = json!({"query": {"nested": {"path": "c", "query": query, "inner_hits": {}}}});

    assert_eq!(large().hits(&body), "2: 2000\n3: 3000\n4: 4000\n5: 5000\n");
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
fn objects_have_the_id_that_a_search_shows() {
    let index = index(&[json!({"c": {"k": "a"}})]);
    let nested = json!({"path": "c", "query": {"match_all": {}}, "inner_hits": {}});
    let object = |stored: Value| {
        let body = json!({"query": {"nested": nested}, "stored_fields": stored});
        let hits = index.search(&body, Restriction::default()).hits;
        hits[0]["inner_hits"]["c"]["hits"]["hits"][0]["_id"].clone()
    };

    assert_eq!(object(json!("_none_")), Value::Null);
    assert_eq!(object(json!([])), json!("0"));
}

#[test]
fn deleted_documents_have_no_objects() {
    let index = index(&[json!({"c": {"k": "a"}}), json!({"c": {"k": "a"}})]);
    let (_, shard) = index.engine.index_for("a", "0").unwrap();
    shard.write("0", |_| Ok(Change::Delete)).unwrap();
    index.engine.refresh("a").unwrap();
    let body = json!({"query": {"nested": {
        "path": "c", "query": {"bool": {"must_not": [{"term": {"c.k": "b"}}]}}, "inner_hits": {},
    }}});

    assert_eq!(index.hits(&body), "1: 0\n");
}

#[rstest]
#[case::found_by_the_hidden_field(json!({"term": {"c.k": "secret"}}), json!([]))]
#[case::missing_it(json!({"bool": {"must_not": [{"exists": {"field": "c.k"}}]}}), json!([{"p": 1}]))]
#[case::found_by_another(json!({"term": {"c.p": 1}}), json!([{"p": 1}]))]
fn a_hidden_field_is_in_no_object(#[case] query: Value, #[case] shown: Value) {
    let index = index(&[json!({"c": [{"k": "secret", "p": 1}]})]);
    let hidden = Restriction::new(Vec::new(), &[vec!["~c.k".to_owned()]]);
    let inner = json!({"fields": ["*"], "highlight": {"fields": {"*": {}}}});
    let body = json!({"query": {"nested": {"path": "c", "query": query, "inner_hits": inner}}});

    let hits = index.search(&body, hidden).hits;

    let text = Value::from(hits.clone()).to_string();
    assert!(!text.contains("secret"), "{text}");
    let objects: Vec<&Value> = hits
        .iter()
        .flat_map(|hit| hit["inner_hits"]["c"]["hits"]["hits"].as_array().unwrap())
        .map(|inner| &inner["_source"])
        .collect();
    assert_eq!(json!(objects), shown);
}

/// Inner hits that show no object have no best score.
#[rstest]
#[case::none(0, Value::Null)]
#[case::one(1, json!(1.0))]
fn the_best_score_goes_with_the_hits_shown(#[case] size: u64, #[case] best: Value) {
    let index = index(&[json!({"c": [{"k": "a"}, {"k": "b"}]})]);
    let body = json!({"query": {"nested": {"path": "c", "query": {"match_all": {}}, "inner_hits": {"size": size}}}});

    let hits = index.search(&body, Restriction::default()).hits;

    assert_eq!(hits[0]["inner_hits"]["c"]["hits"]["max_score"], best);
}

/// Without a document that may match there are no objects to search, whatever finds them.
#[rstest]
#[case::terms(json!({"terms": {"c.k": ["x", "y"]}}))]
#[case::numbers(json!({"terms": {"c.p": [7, 8]}}))]
#[case::ids(json!({"ids": {"values": ["x"]}}))]
#[case::prefix(json!({"prefix": {"c.k": "x"}}))]
#[case::wildcard(json!({"wildcard": {"c.k": "x*y"}}))]
#[case::regexp(json!({"regexp": {"c.k": "x.*"}}))]
#[case::fuzzy(json!({"fuzzy": {"c.k": "xyz"}}))]
#[case::range(json!({"range": {"c.k": {"gt": "x"}}}))]
#[case::phrase(json!({"match_phrase": {"c.x": "x y"}}))]
fn no_objects_are_searched(#[case] clause: Value) {
    let index = index(&[
        json!({"c": [{"k": "a", "p": 1, "x": "a b"}]}),
        json!({"n": 1}),
    ]);
    let search = |body: &Value| index.search(body, Restriction::default());
    let both = json!({"bool": {"filter": [clause, {"term": {"c.p": 1}}]}});
    let query = json!({"nested": {"path": "c", "query": both, "inner_hits": {}}});
    assert!(search(&json!({ "query": query })).hits.is_empty());

    let inside = json!({"nested": {"path": "c"}, "aggs": {
        "f": {"filter": clause},
        "back": {"reverse_nested": {}, "aggs": {"f": {"filter": clause}}},
    }});
    let body = json!({"query": {"term": {"n": 1}}, "aggs": {"c": inside}});
    let none = json!({"doc_count": 0});
    let back = json!({"doc_count": 0, "f": none});
    assert_eq!(
        search(&body).aggregations.unwrap()["c"],
        json!({"doc_count": 0, "f": none, "back": back})
    );
}

#[test]
fn a_query_is_unscored_until_its_scores_decide_what_matches() {
    let nesting = Nesting::default();
    assert!(!nesting.is_unscored());
    assert!(nesting.unscored().is_unscored());
    assert!(!nesting.unscored().scored().is_unscored());
}

#[rstest]
#[case::outside(json!({"a": {"terms": {"field": "c.k"}}}), json!([]))]
#[case::own(json!({"a": {"terms": {"field": "n"}}}), json!([{"key": 1, "doc_count": 1}]))]
fn an_aggregation_sees_the_fields_of_documents(#[case] aggs: Value, #[case] buckets: Value) {
    let index = index(&[json!({"n": 1, "c": [{"k": "a"}]})]);
    let found = index.search(&json!({"aggs": aggs}), Restriction::default());
    assert_eq!(found.aggregations.unwrap()["a"]["buckets"], buckets);
}

#[rstest]
#[case::text(json!({"query_string": {"query": "c.k:a"}}))]
#[case::exists(json!({"exists": {"field": "c.k"}}))]
fn an_object_has_its_fields(#[case] query: Value) {
    let index = index(&[
        json!({"c": [{"k": "b"}, {"k": "a"}]}),
        json!({"c": [{"p": 1}]}),
    ]);
    let nested = json!({"query": {"nested": {"path": "c", "query": query, "inner_hits": {}}}});
    let whole = json!({"query": query});
    let found = |body| index.search(body, Restriction::default()).hits.len();
    assert_eq!(found(&nested), 1);
    assert_eq!(found(&whole), 0, "outside of nested");
}
