//! What `profile` counts: the compat tests compare names and keys, since OpenSearch's counts are Lucene's.

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    search::{SearchResult, request, search},
    shard::Change,
};

struct Index {
    _dir: tempfile::TempDir,
    engine: Engine,
}

/// `a`, with 6 documents: `n` counts from 0, `k` is `a` or `b` in turn, and `o` holds two objects.
#[rstest::fixture]
fn index() -> Index {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "long"}, "k": {"type": "keyword"}, "t": {"type": "text"},
        "o": {"type": "nested", "properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    for n in 0..6 {
        let k = ["a", "b"][n % 2];
        let objects = json!([{"k": "x", "n": n}, {"k": "y", "n": 1}]);
        let source = json!({"n": n, "k": k, "t": "red fox", "o": objects}).to_string();
        let (_, shard) = engine.index_for("a", &n.to_string()).unwrap();
        shard
            .write(&n.to_string(), |_| Ok(Change::Index(source)))
            .unwrap();
    }
    engine.refresh("a").unwrap();
    Index { _dir: dir, engine }
}

impl Index {
    fn search(&self, body: &Value) -> SearchResult {
        let (targets, _) = self.engine.search_targets("a").unwrap();
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        search(&targets, &request).unwrap()
    }

    /// The profile of the one shard.
    fn profile(&self, mut body: Value) -> Value {
        body["profile"] = true.into();
        let mut shards = self.search(&body).profile.unwrap();
        assert_eq!(shards.len(), 1);
        shards.remove(0)
    }
}

/// `[type, description, {work: how often}, children]` of a clause, without the work it never did.
fn counted(clause: &Value) -> Value {
    let breakdown = clause["breakdown"].as_object().unwrap();
    let counts = breakdown.iter().filter_map(|(name, count)| {
        let name = name.strip_suffix("_count")?;
        (*count != 0).then(|| (name.to_owned(), count.clone()))
    });
    let children = clause["children"].as_array();
    let children: Vec<Value> = children.into_iter().flatten().map(counted).collect();
    let counts = Value::Object(counts.collect());
    json!([clause["type"], clause["description"], counts, children])
}

#[rstest]
fn each_clause_counts_its_own_work(index: Index) {
    let profile = index.profile(json!({"query": {"bool": {
        "must": [{"match": {"t": "fox"}}], "filter": [{"term": {"k": "a"}}],
    }}}));

    let query = profile["searches"][0]["query"].as_array().unwrap();
    assert_eq!(query.len(), 1);
    let [kind, description, counts, children] = counted(&query[0])
        .as_array()
        .unwrap()
        .clone()
        .try_into()
        .unwrap();
    assert_eq!(kind, "BooleanQuery");
    assert_eq!(description, "+t:fox #ConstantScore(k:a)");
    assert_eq!(
        counts,
        json!({"create_weight": 1, "build_scorer": 1, "next_doc": 3, "score": 3})
    );
    let names: Vec<(&Value, &Value)> = children
        .as_array()
        .unwrap()
        .iter()
        .map(|one| (&one[0], &one[1]))
        .collect();
    assert_eq!(
        names,
        [
            (&json!("ConstantScoreQuery"), &json!("ConstantScore(k:a)")),
            (&json!("TermQuery"), &json!("t:fox")),
        ]
    );
    // Only the clause that scores is asked for scores.
    assert_eq!(
        (&children[0][2]["score"], &children[1][2]["score"]),
        (&Value::Null, &json!(3))
    );
}

/// The time of a clause has that of its children in it, and `time_in_nanos` is the sum of its breakdown.
#[rstest]
fn times_add_up(index: Index) {
    let profile = index
        .profile(json!({"query": {"constant_score": {"filter": {"range": {"n": {"gte": 1}}}}}}));

    let query = &profile["searches"][0]["query"][0];
    let nanos = |clause: &Value| clause["time_in_nanos"].as_u64().unwrap();
    let breakdown = query["breakdown"].as_object().unwrap().iter();
    let parts = breakdown.filter(|(name, _)| !name.ends_with("_count"));
    assert_eq!(
        parts.map(|(_, spent)| spent.as_u64().unwrap()).sum::<u64>(),
        nanos(query)
    );
    assert!(
        nanos(query) > nanos(&query["children"][0]) && nanos(&query["children"][0]) > 0,
        "{query}"
    );
    assert!(profile["searches"][0]["rewrite_time"].as_u64() > Some(0));
}

#[rstest]
#[case::boost(json!({"match": {"t": {"query": "red", "boost": 2}}}), "BoostQuery", "(t:red)^2.0")]
#[case::words(json!({"match": {"t": "red fox"}}), "BooleanQuery", "t:red t:fox")]
#[case::any(json!({"dis_max": {"queries": [{"match": {"t": "red"}}, {"match": {"t": "fox"}}]}}), "DisjunctionMaxQuery", "(t:red | t:fox)")]
#[case::query_string(json!({"query_string": {"query": "t:red AND t:fox"}}), "BooleanQuery", "+t:red +t:fox")]
#[case::prefix(json!({"prefix": {"k": "a"}}), "PrefixQuery", "k:a*")]
#[case::nothing(json!({"match_none": {}}), "MatchNoDocsQuery", "MatchNoDocsQuery(\"User requested \"match_none\" query.\")")]
fn a_clause_has_lucenes_name(
    #[case] query: Value,
    #[case] kind: &str,
    #[case] description: &str,
    index: Index,
) {
    let profile = index.profile(json!({"query": query}));
    let query = &profile["searches"][0]["query"][0];
    assert_eq!(
        (&query["type"], &query["description"]),
        (&json!(kind), &json!(description))
    );
}

/// A `nested` query first finds documents that may match, then compiles its query for their objects.
#[rstest]
fn the_query_inside_nested_is_one_clause_of_it(index: Index) {
    let inner = json!({"bool": {"must": [{"term": {"o.k": "x"}}, {"range": {"o.n": {"gte": 2}}}]}});
    let profile = index.profile(json!({"query": {"nested": {"path": "o", "query": inner}}}));

    let nested = counted(&profile["searches"][0]["query"][0]);
    assert_eq!(nested[0], "OpenSearchToParentBlockJoinQuery");
    let children = nested[3].as_array().unwrap();
    let scored = children.iter().filter(|child| {
        child[1]
            .as_str()
            .unwrap()
            .starts_with("+ConstantScore(o.k:x)")
    });
    assert_eq!(scored.count(), 1, "{nested}");
}

/// The shard looks at `post_filter` for what the query matches, and stops with `terminate_after`.
#[rstest]
#[case::all(json!({}), 6)]
#[case::first_two(json!({"terminate_after": 2}), 3)]
#[case::with_a_score(json!({"min_score": 2.0}), 6)]
fn post_filter_is_a_query_of_its_own(
    #[case] mut body: Value,
    #[case] looked_at: u64,
    index: Index,
) {
    body["query"] = json!({"range": {"n": {"gte": 0}}});
    body["post_filter"] = json!({"term": {"k": "a"}});

    let profile = index.profile(body);

    let query = profile["searches"][0]["query"].as_array().unwrap();
    assert_eq!(query.len(), 2);
    assert_eq!(query[0]["description"], "ConstantScore(k:a)");
    assert_eq!(query[1]["breakdown"]["next_doc_count"], looked_at);
}

#[rstest]
#[case::by_score(json!({}), "TopScoreDocCollector", 6)]
#[case::by_field(json!({"sort": ["n"]}), "SimpleFieldCollector", 0)]
#[case::by_field_with_scores(json!({"sort": ["n"], "track_scores": true}), "SimpleFieldCollector", 6)]
#[case::by_score_first(json!({"sort": ["_score", "n"]}), "SimpleFieldCollector", 6)]
#[case::no_hits(json!({"size": 0}), "EarlyTerminatingCollector", 0)]
fn scores_are_counted_when_the_hits_need_them(
    #[case] mut body: Value,
    #[case] collector: &str,
    #[case] scores: u64,
    index: Index,
) {
    body["query"] = json!({"match": {"t": "red"}});
    let search = &index.profile(body)["searches"][0];
    assert_eq!(search["collector"][0]["name"], collector);
    assert_eq!(search["query"][0]["breakdown"]["score_count"], scores);
}

/// Each aggregation once, the chain that a `composite` runs as left out, with the documents it read.
#[rstest]
fn aggregations_count_the_documents_they_read(index: Index) {
    let profile = index.profile(
        json!({"size": 0, "query": {"range": {"n": {"gte": 2}}}, "aggs": {
            "k": {"terms": {"field": "k"}, "aggs": {"n": {"avg": {"field": "n"}}}},
            "c": {"composite": {"sources": [{"k": {"terms": {"field": "k"}}}]}},
            "all": {"global": {}},
            "best": {"max_bucket": {"buckets_path": "k>n"}},
        }}),
    );

    let shown: Vec<Value> = profile["aggregations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|agg| {
            json!([
                agg["type"],
                agg["description"],
                agg["breakdown"]["collect_count"]
            ])
        })
        .collect();
    assert_eq!(
        shown,
        [
            json!(["CompositeAggregator", "c", 4]),
            json!(["TermsAggregator", "k", 4]),
            json!(["GlobalAggregator", "all", 6]),
        ]
    );
    let collector = &profile["searches"][0]["collector"][0];
    let nanos = |collector: &Value| collector["time_in_nanos"].as_u64().unwrap();
    assert_eq!(collector["name"], "MultiCollector");
    assert_eq!(
        collector["children"][1]["name"],
        "MultiBucketCollector: [best, c, k, all]"
    );
    let children = nanos(&collector["children"][0]) + nanos(&collector["children"][1]);
    assert_eq!(children, nanos(collector));
}

/// The page alone is fetched.
#[rstest]
#[case::page(json!({"from": 1, "size": 3}), json!(3))]
#[case::past_the_end(json!({"from": 6}), Value::Null)]
fn fetch_counts_the_hits_shown(#[case] body: Value, #[case] count: Value, index: Index) {
    let fetch = &index.profile(body)["fetch"];
    assert_eq!(fetch[0]["breakdown"]["process_count"], count);
}

/// The profile changes nothing else of the answer.
#[rstest]
#[case::hits(json!({"query": {"match": {"t": "red fox"}}, "highlight": {"fields": {"t": {}}}}))]
#[case::aggregations(json!({"aggs": {"m": {"min": {"field": "n"}}, "x": {"max": {"field": "n"}}}}))]
#[case::collapsed(json!({"collapse": {"field": "k"}, "sort": [{"n": "desc"}]}))]
#[case::suggested(json!({"suggest": {"s": {"text": "rad", "term": {"field": "t"}}}}))]
fn the_rest_of_the_answer_stays(#[case] mut body: Value, index: Index) {
    let plain = index.search(&body);
    body["profile"] = true.into();
    let profiled = index.search(&body);
    assert!(plain.profile.is_none() && profiled.profile.is_some());
    assert_eq!(
        SearchResult {
            profile: None,
            ..profiled
        },
        plain
    );
}

/// A `bool` runs the words of a `match`, or the clauses of a `bool` in it, as its own. With a clock they stay apart.
#[rstest]
#[case::words(json!({"must": [{"match": {"t": "red fox"}}], "filter": [{"term": {"k": "a"}}]}))]
#[case::nested_should(json!({"should": [{"bool": {"should": [{"match": {"t": "red"}}, {"term": {"k": "b"}}]}}, {"term": {"k": "a"}}]}))]
#[case::nested_must(json!({"must": [{"bool": {"must": [{"match": {"t": "red"}}, {"range": {"n": {"gte": 1}}}]}}, {"term": {"k": "a"}}]}))]
fn no_clause_runs_as_part_of_another(#[case] query: Value, index: Index) {
    fn runs(clause: &Value) -> bool {
        let children = clause["children"].as_array().into_iter().flatten();
        let moves = ["next_doc_count", "advance_count"];
        moves
            .iter()
            .any(|moves| clause["breakdown"][moves].as_u64() > Some(0))
            && children.into_iter().all(runs)
    }
    let profile = index.profile(json!({"query": {"bool": query}}));
    let query = &profile["searches"][0]["query"][0];
    assert_eq!(query["children"].as_array().map(Vec::len), Some(2));
    assert!(runs(query), "{}", counted(query));
}
