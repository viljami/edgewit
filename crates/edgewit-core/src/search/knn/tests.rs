//! What a `knn` query must hold that a comparison with OpenSearch does not show: the nearest of many vectors in several
//! segments, however the columns keep them, and what is said of queries that cannot be answered.

use std::sync::Arc;

use num_traits::AsPrimitive;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    engine::Engine,
    json_tree,
    search::{self, request},
    shard::{Change, Shard},
};

pub struct Index {
    _dir: tempfile::TempDir,
    engine: Engine,
}

/// The parameters of a field `v` of `dimension` dimensions.
pub fn field(dimension: usize, params: Value) -> Value {
    let mut field = json!({"type": "knn_vector", "dimension": dimension});
    let Value::Object(params) = params else {
        panic!("parameters are an object");
    };
    for (name, value) in params {
        field[name] = value;
    }
    field
}

impl Index {
    /// An empty index with `v`, in objects too, and a keyword `k`.
    pub fn new(field: &Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
        let engine = Engine::new(catalog, dir.path(), 15 << 20);
        engine.recover().unwrap();
        let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": {
            "v": field,
            "k": {"type": "keyword"},
            "n": {"type": "nested", "properties": {
                "v": field,
                "k": {"type": "keyword"},
                "m": {"type": "nested", "properties": {"v": field}},
            }},
        }}});
        let body = CreateBody::parse(body.to_string().as_bytes()).unwrap();
        let meta = IndexMeta {
            settings: body.settings,
            mappings: body.mappings,
            ..IndexMeta::new("a").unwrap()
        };
        engine.catalog().create(meta).unwrap();
        Self { _dir: dir, engine }
    }

    fn shard(&self) -> Arc<Shard> {
        self.engine.index_for("a", "0").unwrap().1
    }

    /// Adds `docs`, the first with the id `first`, as a segment of their own.
    pub fn add(&self, first: usize, docs: impl IntoIterator<Item = Value>) {
        for (id, doc) in (first..).zip(docs) {
            let source = doc.to_string();
            let written = self
                .shard()
                .write(&id.to_string(), |_| Ok(Change::Index(source)));
            written.unwrap();
        }
        self.engine.refresh("a").unwrap();
    }

    /// The ids and scores of the hits of a `knn` on `v` with `params`, best first; or why there are none.
    fn find(&self, params: &Value) -> Result<Vec<(usize, f32)>, String> {
        self.query(&json!({"knn": {"v": params}}))
    }

    pub fn query(&self, query: &Value) -> Result<Vec<(usize, f32)>, String> {
        let (targets, _) = self.engine.search_targets("a").unwrap();
        let body = json!({"query": query, "size": 100}).to_string();
        let node = json_tree::parse(&body).unwrap();
        let parsed = request::search(Some(&node), None, None).map_err(|err| err.reason)?;
        let found = search::search(&targets, &parsed).map_err(|err| {
            let cause = err.detail.and_then(|detail| detail.cause);
            cause.map_or(err.reason, |cause| cause.reason)
        })?;
        let hit = |hit: &Value| {
            let score = hit["_score"].as_f64().unwrap().as_();
            (hit["_id"].as_str().unwrap().parse().unwrap(), score)
        };
        Ok(found.hits.iter().map(hit).collect())
    }

    fn ids(&self, params: &Value) -> Vec<usize> {
        let found = self.find(params).unwrap();
        found.into_iter().map(|(id, _)| id).collect()
    }
}

/// `count` vectors of 5 whole numbers, from -99 to 99 or from 0 to 99.
fn vectors(count: usize, below_zero: bool) -> Vec<Vec<f32>> {
    let of = |n: usize| -> f32 {
        let mixed = (n + 1) * 48_271 % 65_537 * 48_271 % 65_537;
        let size: f32 = (mixed % 100).as_();
        if below_zero && mixed.is_multiple_of(3) {
            -size
        } else {
            size
        }
    };
    (0..count)
        .map(|doc| (0..5).map(|n| of(doc * 5 + n)).collect())
        .collect()
}

/// Documents for `vectors`, of the kinds `a`, `b` and `c` by turns.
fn documents(vectors: &[Vec<f32>]) -> impl Iterator<Item = Value> {
    let kinds = ["a", "b", "c"].into_iter().cycle();
    vectors
        .iter()
        .zip(kinds)
        .map(|(vector, k)| json!({"v": vector, "k": k}))
}

/// The ids of the `most` vectors nearest to `to` among those `kept`.
fn nearest(
    vectors: &[Vec<f32>],
    to: &[f32],
    most: usize,
    kept: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let mut ids: Vec<usize> = (0..vectors.len()).filter(|id| kept(*id)).collect();
    ids.sort_by(|a, b| between(&vectors[*a], to).total_cmp(&between(&vectors[*b], to)));
    ids.truncate(most);
    ids
}

/// The square of the distance between two vectors.
fn between(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

/// Numbers below 0 set the highest bit of what a column holds, which makes another kind of column of it.
#[rstest]
#[case::floats("float", true)]
#[case::floats_of_no_sign("float", false)]
#[case::halves("half_float", true)]
#[case::bytes("byte", true)]
#[case::bytes_of_no_sign("byte", false)]
fn the_nearest_of_every_segment_are_found(#[case] data_type: &str, #[case] below_zero: bool) {
    let index = Index::new(&field(5, json!({"data_type": data_type})));
    let mut all = vectors(21, false);
    all.extend(vectors(80, below_zero).split_off(21));
    index.add(0, documents(&all[..21]));
    index.add(21, documents(&all[21..69]));
    index.add(69, documents(&all[69..]));
    let to = [31.0, 41.0, 59.0, 26.0, 53.0];
    let by_kind = json!({"vector": to, "k": 7, "filter": {"term": {"k": "b"}}});

    for _ in 0..2 {
        let plain = index.ids(&json!({"vector": to, "k": 7}));
        assert_eq!(plain, nearest(&all, &to, 7, |_| true));
        assert_eq!(index.ids(&by_kind), nearest(&all, &to, 7, |id| id % 3 == 1));
        index.shard().force_merge(1).unwrap();
    }
}

#[test]
fn a_deleted_document_makes_room_for_the_next() {
    let index = Index::new(&field(1, json!({})));
    index.add(0, (0..5).map(|n| json!({"v": [n]})));
    index.shard().write("0", |_| Ok(Change::Delete)).unwrap();
    index.add(5, [json!({"k": "without a vector"})]);

    assert_eq!(index.ids(&json!({"vector": [0], "k": 2})), [1, 2]);
}

#[test]
fn of_vectors_as_near_the_first_are_kept() {
    let index = Index::new(&field(1, json!({})));
    index.add(0, [2, 1, 1, 1].map(|n| json!({"v": [n]})));

    assert_eq!(index.ids(&json!({"vector": [0], "k": 2})), [1, 2]);
}

#[test]
fn nothing_is_near_a_vector_that_is_not_finite() {
    let index = Index::new(&field(2, json!({})));
    index.add(0, [json!({"v": [1, 1]})]);

    for number in [json!(1e39), json!("NaN")] {
        let found = index.find(&json!({"vector": [number, 1], "k": 1}));
        assert_eq!(found, Ok(vec![]));
    }
}

#[test]
fn a_boost_multiplies_the_scores() {
    let index = Index::new(&field(2, json!({})));
    index.add(0, [json!({"v": [1, 1]}), json!({"v": [2, 2]})]);

    let found = index.find(&json!({"vector": [1, 0], "k": 2, "boost": 2}));

    assert_eq!(found, Ok(vec![(0, 1.0), (1, 2.0 / 6.0)]));
}

/// Distances of 0, 1 and 4 from the query, or products of 1, 2 and 3 with it.
#[rstest]
#[case::distance("l2", "faiss", json!({"max_distance": 1}), &[0])]
#[case::distance_of_lucene("l2", "lucene", json!({"max_distance": 1}), &[0, 1])]
#[case::score("l2", "faiss", json!({"min_score": 0.5}), &[0])]
#[case::score_of_lucene("l2", "lucene", json!({"min_score": 0.5}), &[0, 1])]
#[case::product("innerproduct", "faiss", json!({"max_distance": -2}), &[2])]
#[case::product_of_lucene("innerproduct", "lucene", json!({"max_distance": 2}), &[2, 1])]
#[case::product_score("innerproduct", "faiss", json!({"min_score": 2.5}), &[2, 1])]
fn a_limit_is_within_it_for_lucene_alone(
    #[case] space: &str,
    #[case] engine: &str,
    #[case] limit: Value,
    #[case] ids: &[usize],
) {
    let index = Index::new(&field(1, json!({"space_type": space, "engine": engine})));
    index.add(0, (1..4).map(|n| json!({"v": [n]})));
    let mut params = limit;
    params["vector"] = json!([1]);

    assert_eq!(index.ids(&params), ids);
}

#[test]
fn bits_are_compared_by_how_many_differ() {
    let index = Index::new(&field(8, json!({"data_type": "binary"})));
    index.add(0, [7, 0, -1].map(|n| json!({"v": [n]})));

    let found = index.find(&json!({"vector": [3], "k": 2}));

    assert_eq!(found, Ok(vec![(0, 0.5), (1, 1.0 / 3.0)]));
}

#[test]
fn an_unmapped_field_finds_nothing_when_it_may() {
    let index = Index::new(&field(1, json!({})));
    index.add(0, [json!({"v": [1]})]);
    let query = |ignored: bool| {
        index.query(&json!({"knn": {"zz": {"vector": [1], "k": 1, "ignore_unmapped": ignored}}}))
    };

    assert_eq!(query(true), Ok(vec![]));
    assert_eq!(
        query(false).unwrap_err(),
        "failed to create query: Field 'zz' is not knn_vector type."
    );
}

#[rstest]
#[case::dimension(json!({}), json!({"vector": [1], "k": 1}),
    "Query vector has invalid dimension: 1. Dimension should be: 8")]
#[case::bits(json!({"data_type": "binary"}), json!({"vector": [1, 2], "k": 1}),
    "Query vector has invalid dimension: 16. Dimension should be: 8")]
#[case::no_length(json!({"space_type": "cosinesimil"}), json!({"vector": [0, 0, 0, 0, 0, 0, 0, 0], "k": 1}),
    "Cannot normalize a zero-length vector")]
#[case::negative_distance(json!({}), json!({"vector": [0, 0, 0, 0, 0, 0, 0, 0], "max_distance": -1}),
    "[knn] requires distance to be non-negative for space type: L2")]
#[case::high_score(json!({}), json!({"vector": [0, 0, 0, 0, 0, 0, 0, 0], "min_score": 2}),
    "[knn] requires score to be in the range [0, 1] for space type: L2")]
#[case::limit_of_bits(json!({"data_type": "binary"}), json!({"vector": [1], "min_score": 0.5}),
    "Radial search is not supported for this configuration: engine=FAISS, data_type=BINARY, method=hnsw, compression=1x")]
#[case::not_nested(json!({}), json!({"vector": [0, 0, 0, 0, 0, 0, 0, 0], "k": 1, "expand_nested_docs": true}),
    "Invalid value provided for the [expand_nested_docs] field. [expand_nested_docs] is only supported with a nested field.")]
fn a_query_that_does_not_fit_its_field(
    #[case] params: Value,
    #[case] query: Value,
    #[case] why: &str,
) {
    let index = Index::new(&field(8, params));

    assert_eq!(
        index.find(&query).unwrap_err(),
        format!("failed to create query: {why}")
    );
}

#[test]
fn zero_distances_and_whole_scores_are_limits_too() {
    let index = Index::new(&field(1, json!({"engine": "lucene"})));
    index.add(0, (1..4).map(|n| json!({"v": [n]})));

    assert_eq!(index.ids(&json!({"vector": [2], "max_distance": 0})), [1]);
    assert_eq!(index.ids(&json!({"vector": [2], "min_score": 1})), [1]);
}

/// The documents that the objects of `parts` are in: none in the first, one in the second, two in the third, three in the
/// fourth, and again.
fn owners(parts: usize) -> Vec<usize> {
    let of_each = |doc: usize| std::iter::repeat_n(doc, doc % 4);
    (0..).flat_map(of_each).take(parts).collect()
}

/// Every object is of the kind `a` or `b`, by turns, and the nearest of a document's objects gives it its place.
#[rstest]
#[case::any(json!({}), |_| true)]
#[case::of_objects(json!({"filter": {"nested": {"path": "n", "query": {"term": {"n.k": "b"}}}}}), |part| part % 2 == 1)]
#[case::of_documents(json!({"filter": {"term": {"k": "odd"}}}), |part| owners(90)[part] % 2 == 1)]
fn documents_are_found_by_their_nearest_object(
    #[case] filter: Value,
    #[case] takes: fn(usize) -> bool,
    #[values(json!({}), json!({"data_type": "byte"}), json!({"mode": "on_disk"}))] params: Value,
) {
    let index = Index::new(&field(5, params));
    let (parts, owners) = (vectors(90, true), owners(90));
    let docs: Vec<Value> = (0..=owners[89])
        .map(|doc| {
            let own = (0..90).filter(|part| owners[*part] == doc);
            let own = own.map(|part| json!({"v": parts[part], "k": (["a", "b"][part % 2])}));
            json!({"n": own.collect::<Vec<_>>(), "k": (["even", "odd"][doc % 2])})
        })
        .collect();
    let (one, two) = docs.split_at(17);
    index.add(0, one.iter().cloned());
    index.add(17, two.iter().cloned());
    let to = [31.0, 41.0, 59.0, 26.0, 53.0];
    let mut expected: Vec<(usize, f32)> = Vec::new();
    for part in nearest(&parts, &to, 90, takes) {
        if expected.iter().all(|(doc, _)| *doc != owners[part]) {
            expected.push((owners[part], 1.0 / (1.0 + between(&parts[part], &to))));
        }
    }
    expected.truncate(6);
    let mut knn = filter;
    knn["vector"] = json!(to);
    knn["k"] = json!(6);
    let query = json!({"nested": {"path": "n", "query": {"knn": {"n.v": knn}}}});

    for _ in 0..2 {
        let mut found = index.query(&query).unwrap();
        // Those with the same score come in the order of their segments.
        found.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        assert_eq!(found, expected);
        index.shard().force_merge(1).unwrap();
    }
}

#[test]
fn a_vector_of_objects_is_not_one_of_their_document() {
    let index = Index::new(&field(1, json!({})));
    index.add(0, [json!({"n": {"v": [1], "m": {"v": [1]}}, "v": [2]})]);
    let knn = |field: &str| json!({"knn": {field: {"vector": [1], "k": 1}}});

    assert_eq!(index.query(&knn("n.v")), Ok(vec![]));
    for (field, found) in [("v", vec![]), ("n.v", vec![(0, 1.0)]), ("n.m.v", vec![])] {
        let inside = json!({"nested": {"path": "n", "query": knn(field)}});
        assert_eq!(index.query(&inside), Ok(found));
    }
}

/// Three hundred vectors, of which only the hundred with the nearest sketches are compared in full.
#[rstest]
#[case::kept_whole(json!({}), 1, true)]
#[case::as_many_as_asked_for(json!({"mode": "on_disk"}), 1, false)]
#[case::three_for_each(json!({"mode": "on_disk"}), 3, true)]
#[case::compressed(json!({"compression_level": "8x"}), 1, false)]
#[case::little_compressed(json!({"mode": "on_disk", "compression_level": "4x"}), 1, true)]
fn sketches_choose_what_is_compared_in_full(
    #[case] params: Value,
    #[case] oversample: u8,
    #[case] is_exact: bool,
) {
    let index = Index::new(&field(5, params));
    let all = vectors(300, true);
    index.add(0, documents(&all[..120]));
    index.add(120, documents(&all[120..]));
    let to = [31.0, 41.0, 59.0, 26.0, 53.0];
    let mut expected = nearest(&all, &to, 100, |_| true);
    let mut found = index.ids(&json!({
        "vector": to, "k": 100, "rescore": {"oversample_factor": oversample},
    }));

    assert_eq!(found.len(), 100);
    found.sort_unstable();
    expected.sort_unstable();
    assert_eq!(found == expected, is_exact);
}

#[test]
fn a_hundred_are_compared_in_full_at_least() {
    let index = Index::new(&field(5, json!({"mode": "on_disk"})));
    let all = vectors(300, true);
    index.add(0, documents(&all));
    let to = [31.0, 41.0, 59.0, 26.0, 53.0];
    let few = json!({"vector": to, "k": 5, "rescore": {"oversample_factor": 1}});

    assert_eq!(index.ids(&few), nearest(&all, &to, 5, |_| true));
}

/// Every document has an object with the very vector asked for, which says nothing of its own.
#[test]
fn each_field_has_its_own_sketches() {
    let index = Index::new(&field(5, json!({"mode": "on_disk"})));
    let all = vectors(300, true);
    let to = [31.0, 41.0, 59.0, 26.0, 53.0];
    let with_objects = all
        .iter()
        .map(|vector| json!({"v": vector, "n": {"v": to}}));
    index.add(0, with_objects);

    let found = index.ids(&json!({"vector": to, "k": 5}));

    assert_eq!(found, nearest(&all, &to, 5, |_| true));
}

/// The vectors of an older release have no sketches, also after a merge with those that do.
#[test]
fn vectors_without_sketches_are_found_too() {
    let index = Index::new(&field(1, json!({})));
    let near = json!({"vector": [0], "k": 3});
    index.add(0, [json!({"v": [1]}), json!({"v": [3]})]);
    let sketched = Index::new(&field(1, json!({"mode": "on_disk"})));
    let mappings = sketched.engine.catalog().get("a").unwrap().mappings;
    let changed = index.engine.catalog().update(&["a".to_owned()], |meta| {
        meta.mappings = mappings.clone();
        Ok(())
    });
    changed.unwrap();
    index.add(2, [json!({"v": [2]}), json!({"v": [4]})]);

    for _ in 0..2 {
        assert_eq!(index.ids(&near), [0, 2, 1]);
        index.shard().force_merge(1).unwrap();
    }
}

/// More than are compared in full when documents are looked for, and more than `k`.
#[test]
fn every_object_of_a_document_counts_when_asked() {
    let index = Index::new(&field(1, json!({"mode": "on_disk"})));
    index.add(0, [json!({"n": vec![json!({"v": [1]}); 120]})]);
    let knn = json!({"knn": {"n.v": {"vector": [1], "k": 1, "expand_nested_docs": true}}});
    let query = json!({"nested": {"path": "n", "score_mode": "sum", "query": knn}});

    assert_eq!(index.query(&query), Ok(vec![(0, 120.0)]));
}

#[test]
fn two_queries_in_one_find_their_own_documents() {
    let index = Index::new(&field(1, json!({})));
    index.add(0, [1, 5, 9].map(|n| json!({"n": {"v": [n]}})));
    let near = |to: i32| json!({"knn": {"n.v": {"vector": [to], "k": 1}}});
    let either = json!({"bool": {"should": [near(1), near(9)]}});

    let found = index.query(&json!({"nested": {"path": "n", "query": either}}));

    assert_eq!(found, Ok(vec![(0, 1.0), (2, 1.0)]));
}

/// Only a filter on the objects that have the vectors chooses among those.
#[test]
fn a_filter_on_other_objects_is_on_the_document() {
    let index = Index::new(&field(1, json!({})));
    let with_inner = json!({"v": [3], "m": {"v": [7]}});
    index.add(
        0,
        [
            json!({"n": [{"v": [1]}, with_inner]}),
            json!({"n": {"v": [1]}}),
        ],
    );
    let filter = json!({"nested": {"path": "n.m", "query": {"exists": {"field": "n.m.v"}}}});
    let knn = json!({"knn": {"n.v": {"vector": [1], "k": 2, "filter": filter}}});

    let found = index.query(&json!({"nested": {"path": "n", "query": knn}}));

    assert_eq!(found, Ok(vec![(0, 1.0)]));
}

/// The filter is not told what else the query asks for, so the clauses beside the search come after the nearest.
#[test]
fn a_filter_on_objects_lets_through_what_other_clauses_leave_out() {
    let index = Index::new(&field(1, json!({})));
    index.add(0, (0..6).map(|n| json!({"v": [n], "n": [{"k": "a"}]})));
    let objects = json!({"bool": {"must_not": {"term": {"n.k": "b"}}}});
    let filter = json!({"nested": {"path": "n", "query": objects}});
    let knn = json!({"knn": {"v": {"vector": [0], "k": 3, "filter": filter}}});
    let beside = json!([{"ids": {"values": ["2", "3", "4"]}}, filter]);

    let found =
        index.query(&json!({"bool": {"filter": beside, "should": knn, "minimum_should_match": 1}}));

    assert_eq!(found, Ok(vec![(2, 0.2)]));
}

mod aggregated;
mod shown;
