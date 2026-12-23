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

/// The index `so1` of eight documents, `0` to `7`, whose `n` is the number and `k` is `a` or `b`.
fn index() -> Index {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("so1").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "integer"}, "k": {"type": "keyword"},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    for n in 0..8 {
        let key = ["a", "b"][n % 2];
        let source = json!({"n": n, "k": key}).to_string();
        let (_, shard) = engine.index_for("so1", &n.to_string()).unwrap();
        shard
            .write(&n.to_string(), |_| Ok(Change::Index(source)))
            .unwrap();
    }
    engine.refresh("so1").unwrap();
    Index { _dir: dir, engine }
}

impl Index {
    /// The `_id`s and scores of the hits of `query` for a user with `restrictions`.
    fn hits(&self, query: &Value, restrictions: &Restrictions) -> Vec<(String, f64)> {
        let (targets, filters) = self.engine.search_targets("so1").unwrap();
        let (targets, filters) = apply(targets, filters, restrictions);
        let node = json_tree::parse(&json!({"query": query}).to_string()).unwrap();
        let mut parsed = request::search(Some(&node), None, None).unwrap();
        parsed.filters = filters;
        let found = search::search(&targets, &parsed).unwrap();
        let hits = found.hits.iter();
        hits.map(|hit| {
            let id = hit["_id"].as_str().unwrap().to_owned();
            (id, hit["_score"].as_f64().unwrap())
        })
        .collect()
    }
}

/// The scores that OpenSearch 3.10.1 gives the same documents in an index of the same name.
#[rstest]
#[case::by_a_number(json!({"seed": 10, "field": "n"}), &["2", "7", "5", "1", "0", "4", "6", "3"], 0.751_803_34)]
#[case::by_seq_no(json!({"seed": 10, "field": "_seq_no"}), &["2", "7", "5", "1", "0", "4", "6", "3"], 0.751_803_34)]
#[case::by_a_text_seed(json!({"seed": "abc", "field": "n"}), &["2", "6", "3", "7", "5", "1", "4", "0"], 0.943_227_65)]
#[case::by_id(json!({"seed": 7, "field": "_id"}), &["0", "4", "5", "3", "2", "7", "6", "1"], 0.915_976_9)]
fn a_seed_scores_as_opensearch(#[case] random: Value, #[case] ids: &[&str], #[case] best: f64) {
    let hits = index().hits(
        &json!({"function_score": {"random_score": random}}),
        &Restrictions::new(),
    );
    let found: Vec<&str> = hits.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(found, ids);
    assert!((hits[0].1 - best).abs() < 1e-9, "{hits:?}");
}

/// A field the user may not see is one the index does not have, whatever its documents hold.
#[test]
fn a_hidden_field_scores_as_a_missing_one() {
    let hidden = Restriction::new(Vec::new(), &[vec!["~n".to_owned()]]);
    let query = json!({"function_score": {"field_value_factor": {"field": "n", "missing": 9}}});
    let hits = index().hits(&query, &Restrictions::from([("so1".to_owned(), hidden)]));
    assert_eq!(hits.len(), 8);
    assert!(
        hits.iter().all(|(_, score)| (score - 9.0).abs() < 1e-9),
        "{hits:?}"
    );
}
