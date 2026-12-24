use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::IndexError,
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
        self.search(query, restrictions).unwrap()
    }

    fn search(
        &self,
        query: &Value,
        restrictions: &Restrictions,
    ) -> Result<Vec<(String, f64)>, IndexError> {
        let (targets, filters) = self.engine.search_targets("so1").unwrap();
        let (targets, filters) = apply(targets, filters, restrictions);
        let node = json_tree::parse(&json!({"query": query}).to_string()).unwrap();
        let mut parsed = request::search(Some(&node), None, None).unwrap();
        parsed.filters = filters;
        let found = search::search(&targets, &parsed)?;
        let hits = found.hits.iter();
        Ok(hits
            .map(|hit| {
                let id = hit["_id"].as_str().unwrap().to_owned();
                (id, hit["_score"].as_f64().unwrap())
            })
            .collect())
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

/// `n` as a score, which documents without `n` do not have.
fn by_n(options: &Value) -> Value {
    let mut inner = json!({"field_value_factor": {"field": "n"}});
    for (name, value) in options.as_object().into_iter().flatten() {
        inner[name] = value.clone();
    }
    json!({"function_score": inner})
}

/// The documents 0 to 7, and `none` and `gone` without `n`, whose `k` is `b`; `gone` is deleted.
fn with_missing() -> Index {
    let index = index();
    for id in ["none", "gone"] {
        let (_, shard) = index.engine.index_for("so1", id).unwrap();
        let source = json!({"k": "b"}).to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }
    index.engine.refresh("so1").unwrap();
    let (_, shard) = index.engine.index_for("so1", "gone").unwrap();
    shard.write("gone", |_| Ok(Change::Delete)).unwrap();
    index.engine.refresh("so1").unwrap();
    index
}

/// A document that another clause leaves out gets no score, so that it lacks the field does not matter.
#[rstest]
#[case::filter(json!({"filter": {"term": {"k": "a"}}, "must": by_n(&json!({}))}), &["6", "4", "2", "0"])]
#[case::should(json!({"filter": {"term": {"k": "a"}}, "should": by_n(&json!({}))}), &["6", "4", "2", "0"])]
#[case::must_not(json!({"must_not": {"term": {"k": "b"}}, "must": by_n(&json!({}))}), &["6", "4", "2", "0"])]
#[case::least(json!({"filter": {"term": {"k": "a"}}, "must": by_n(&json!({"min_score": 3}))}), &["6", "4"])]
#[case::dis_max(
    json!({"filter": {"term": {"k": "a"}}, "must": {"dis_max": {"queries": [by_n(&json!({})), {"term": {"n": 0}}]}}}),
    &["6", "4", "2", "0"]
)]
#[case::boosting(
    json!({"filter": {"term": {"k": "a"}}, "must": {"boosting": {
        "positive": by_n(&json!({})), "negative": {"term": {"n": 6}}, "negative_boost": 0.5,
    }}}),
    &["4", "6", "2", "0"]
)]
#[case::nested_scores(
    json!({"filter": {"term": {"k": "a"}}, "must": by_n(&json!({"query": by_n(&json!({}))}))}),
    &["6", "4", "2", "0"]
)]
fn a_document_left_out_needs_no_score(#[case] clauses: Value, #[case] ids: &[&str]) {
    let hits = with_missing().hits(&json!({"bool": clauses}), &Restrictions::new());
    let found: Vec<&str> = hits.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(found, ids);
}

#[rstest]
#[case::alone(by_n(&json!({})))]
#[case::least(by_n(&json!({"min_score": 3})))]
#[case::among_the_matches(json!({"bool": {"filter": {"term": {"k": "b"}}, "must": by_n(&json!({}))}}))]
#[case::left_out_by_its_score(json!({"bool": {"must_not": by_n(&json!({"min_score": 3}))}}))]
fn a_match_without_the_field_fails_the_search(#[case] query: Value) {
    let index = with_missing();
    let error = index.search(&query, &Restrictions::new()).unwrap_err();
    let cause = error.detail.unwrap().cause.unwrap();
    assert_eq!(cause.reason, "Missing value for field [n]");
    // The next search of the thread knows nothing of it.
    let all = index.hits(&json!({"match_all": {}}), &Restrictions::new());
    assert_eq!(all.len(), 9);
}

/// A deleted document has no value to miss.
#[test]
fn a_deleted_document_gets_no_score() {
    let index = with_missing();
    let (_, shard) = index.engine.index_for("so1", "none").unwrap();
    shard.write("none", |_| Ok(Change::Delete)).unwrap();
    index.engine.refresh("so1").unwrap();
    let filtered = json!({"bool": {"must_not": by_n(&json!({"min_score": 3}))}});
    assert_eq!(index.hits(&by_n(&json!({})), &Restrictions::new()).len(), 8);
    assert_eq!(index.hits(&filtered, &Restrictions::new()).len(), 3);
}

/// The boost of a query counts once, whatever stands around it.
#[rstest]
#[case::function_score(by_n(&json!({"query": {"term": {"n": 6}}, "boost": 4})), 24.0)]
#[case::boosting(
    json!({"boosting": {
        "positive": by_n(&json!({"query": {"term": {"n": 6}}})), "negative": {"term": {"k": "a"}},
        "negative_boost": 0.5, "boost": 4,
    }}),
    12.0
)]
#[case::around_the_scores(
    json!({"function_score": {"boost": 4, "weight": 1, "query": {"boosting": {
        "positive": by_n(&json!({"query": {"term": {"n": 6}}})), "negative": {"term": {"k": "b"}},
        "negative_boost": 0.5, "boost": 0.5,
    }}}}),
    12.0
)]
fn a_boost_counts_once(#[case] query: Value, #[case] score: f64) {
    let hits = index().hits(&query, &Restrictions::new());
    assert_eq!(hits, [("6".to_owned(), score)]);
}
