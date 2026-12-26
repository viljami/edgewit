//! `join` (ADR 0232) without a node around it: over several segments, with many parents, and what OpenSearch has no answer to
//! compare with. The compat tests compare the rest (`join.rs`, `join_queries.rs`, `join_aggregations.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open, request, search};
use crate::{json_tree, mapping::Mappings, search::query, shard::Change};

mod wide;

fn empty() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    let relations = json!({"q": ["a", "c.d"], "a": "v"});
    meta.mappings = Mappings::parse(&json!({"properties": {
        "j": {"type": "join", "relations": relations},
        "k": {"type": "keyword"},
        "n": {"type": "integer"},
        "when": {"type": "date"},
        "list": {"type": "nested", "properties": {"n": {"type": "integer"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    Items { dir, engine }
}

fn child(name: &str, parent: &str) -> Value {
    json!({"name": name, "parent": parent})
}

/// The scores that OpenSearch 3.10.1 gives the same documents.
#[rstest]
#[case::parent(json!({"term": {"j": "q"}}), 2, 0.213_638_01)]
#[case::boosted_child(json!({"term": {"j": {"value": "a", "boost": 2}}}), 1, 0.891_662_96)]
fn a_relation_is_scored_as_a_word(#[case] query: Value, #[case] hits: usize, #[case] score: f64) {
    let items = empty();
    let documents = [
        json!({"j": "q"}),
        json!({"j": "q"}),
        json!({"j": child("a", "0")}),
        json!({}),
    ];
    for (id, document) in documents.iter().enumerate() {
        items.put(&id.to_string(), document);
    }
    items.engine.refresh("items").unwrap();
    let found = items.search(&json!({ "query": query })).unwrap();
    let scores: Vec<&Value> = found.hits.iter().map(|hit| &hit["_score"]).collect();
    assert_eq!(scores, vec![&json!(score); hits]);
}

/// Two questions with answers and a vote, each kind in a segment of its own, the children first.
#[fixture]
fn posts() -> Items {
    let items = empty();
    let segments = [
        vec![
            ("v1", json!({"j": child("v", "a1"), "n": 100})),
            ("a1", json!({"j": child("a", "q1"), "k": "x", "n": 1})),
            ("a2", json!({"j": child("a", "q1"), "k": "y", "n": 2})),
        ],
        vec![
            ("a3", json!({"j": child("a", "q2"), "k": "y", "n": 3})),
            ("a4", json!({"j": child("a", "none"), "k": "x", "n": 4})),
            ("q1", json!({"j": "q", "k": "x", "n": 10})),
        ],
        vec![
            ("q2", json!({"j": "q", "k": "y", "n": 20})),
            ("q3", json!({"j": "q", "k": "y", "n": 30})),
            ("c1", json!({"j": child("c.d", "q3"), "k": "x", "n": 5})),
            ("z", json!({"k": "x", "n": 0, "list": [{"n": 1}, {"n": 2}]})),
        ],
    ];
    for documents in segments {
        for (id, source) in documents {
            items.put(id, &source);
        }
        items.engine.refresh("items").unwrap();
    }
    items
}

#[rstest]
#[case::parents(json!({"has_child": {"type": "a", "query": {"match_all": {}}}}), &["q1", "q2"])]
#[case::parents_of_some(json!({"has_child": {"type": "a", "query": {"term": {"k": "x"}}}}), &["q1"])]
#[case::parents_by_count(json!({"has_child": {"type": "a", "query": {"match_all": {}}, "min_children": 2}}), &["q1"])]
#[case::parents_by_least_count(json!({"has_child": {"type": "a", "query": {"match_all": {}}, "max_children": 1}}), &["q2"])]
#[case::a_name_with_a_dot(json!({"has_child": {"type": "c.d", "query": {"match_all": {}}}}), &["q3"])]
#[case::children(json!({"has_parent": {"parent_type": "q", "query": {"range": {"n": {"gte": 20}}}}}), &["a3", "c1"])]
#[case::grandparents(json!({"has_child": {"type": "a", "query": {"has_child": {"type": "v", "query": {"match_all": {}}}}}}), &["q1"])]
#[case::children_of(json!({"parent_id": {"type": "a", "id": "q1"}}), &["a1", "a2"])]
#[case::children_of_nobody(json!({"parent_id": {"type": "a", "id": "none"}}), &["a4"])]
#[case::not_the_other_children(json!({"parent_id": {"type": "a", "id": "q3"}}), &[])]
fn relatives_are_found_over_segments(
    posts: Items,
    #[case] query: Value,
    #[case] expected: &[&str],
) {
    let body = json!({"query": query, "sort": ["n"]});
    assert_eq!(posts.ids(&body), expected);
}

#[rstest]
#[case::sum("sum", 6.0)]
#[case::avg("avg", 3.0)]
#[case::max("max", 4.0)]
#[case::min("min", 2.0)]
#[case::none("none", 1.0)]
fn scores_add_up_over_segments(#[case] mode: &str, #[case] expected: f64) {
    let items = empty();
    for (id, source) in [
        ("a1", json!({"j": child("a", "q1"), "n": 2})),
        ("q1", json!({"j": "q"})),
        ("a2", json!({"j": child("a", "q1"), "n": 4})),
    ] {
        items.put(id, &source);
        items.engine.refresh("items").unwrap();
    }
    let number = json!({"function_score": {"field_value_factor": {"field": "n", "missing": 0}}});
    let query =
        json!({"has_child": {"type": "a", "query": number, "score_mode": mode, "boost": 0.5}});

    let found = items.search(&json!({"query": query})).unwrap();

    assert_eq!(found.hits[0]["_score"], json!(expected / 2.0));
}

/// `match_all` gives each child its boost, which counts only where the scores do.
#[rstest]
#[case::sum("sum", 6.0)]
#[case::max("max", 3.0)]
#[case::none("none", 1.0)]
fn every_child_has_the_same_score(posts: Items, #[case] mode: &str, #[case] expected: f64) {
    let every = json!({"match_all": {"boost": 3}});
    let query =
        json!({"has_child": {"type": "a", "query": every, "score_mode": mode, "min_children": 2}});

    let found = posts.search(&json!({"query": query})).unwrap();

    assert_eq!(found.hits[0]["_score"], json!(expected));
}

#[rstest]
fn deleted_children_do_not_count(posts: Items) {
    let (_, shard) = posts.engine.index_for("items", "a3").unwrap();
    shard.write("a3", |_| Ok(Change::Delete)).unwrap();
    posts.engine.refresh("items").unwrap();
    let query = json!({"has_child": {"type": "a", "query": {"match_all": {}}}});
    let aggs = json!({"x": {"children": {"type": "a"}}});

    let found = posts.search(&json!({"query": query})).unwrap();
    let counted = posts.search(&json!({"size": 0, "aggs": aggs})).unwrap();

    assert_eq!(found.total, Some((1, true)));
    assert_eq!(counted.aggregations.unwrap()["x"]["doc_count"], 2);
}

/// More ids than are looked up one by one, and a group of matches of more than one block.
#[test]
fn many_parents_are_found_with_a_scan() {
    let items = empty();
    for number in 0..1500 {
        let id = format!("q{number}");
        items.put(&id, &json!({"j": "q", "n": number % 2}));
        items.put(
            &format!("a{number}"),
            &json!({"j": child("a", &id), "n": number % 3}),
        );
    }
    items.engine.refresh("items").unwrap();
    let odd = json!({"term": {"n": 1}});
    let body = json!({
        "query": {"has_child": {"type": "a", "query": {"match_all": {}}}},
        "size": 0,
        "aggs": {"by": {
            "terms": {"field": "n", "order": {"_key": "asc"}},
            "aggs": {"x": {"children": {"type": "a"}, "aggs": {"n": {"sum": {"field": "n"}}}}},
        }},
    });

    let every = items.search(&body).unwrap();
    let some = json!({"query": {"has_parent": {"parent_type": "q", "query": odd}}, "size": 0});
    let some = items.search(&some).unwrap();

    assert_eq!(every.total, Some((1500, true)));
    assert_eq!(some.total, Some((750, true)));
    assert_eq!(
        every.aggregations.unwrap()["by"]["buckets"],
        json!([
            {"key": 0, "doc_count": 750, "x": {"doc_count": 750, "n": {"value": 750.0}}},
            {"key": 1, "doc_count": 750, "x": {"doc_count": 750, "n": {"value": 750.0}}},
        ])
    );
}

fn aggregated(items: &Items, body: &Value) -> Value {
    let found = items.search(body).unwrap();
    found.aggregations.unwrap().into()
}

#[rstest]
fn buckets_lead_to_their_relatives(posts: Items) {
    let sum = json!({"n": {"sum": {"field": "n"}}});
    let body = json!({"size": 0, "aggs": {"k": {"terms": {"field": "k"}, "aggs": {
        "down": {"children": {"type": "a"}, "aggs": sum},
        "up": {"parent": {"type": "a"}, "aggs": {"back": {"children": {"type": "c.d"}}, "n": sum["n"]}},
    }}}});

    let shown = aggregated(&posts, &body);

    assert_eq!(
        shown["k"]["buckets"],
        json!([
            {
                "key": "x", "doc_count": 5,
                "down": {"doc_count": 2, "n": {"value": 3.0}},
                "up": {"doc_count": 1, "back": {"doc_count": 0}, "n": {"value": 10.0}},
            },
            {
                "key": "y", "doc_count": 4,
                "down": {"doc_count": 1, "n": {"value": 3.0}},
                "up": {"doc_count": 2, "back": {"doc_count": 0}, "n": {"value": 30.0}},
            },
        ])
    );
}

/// What needs a step of its own once the search has run also works on the relatives.
#[rstest]
fn relatives_are_aggregated_as_other_documents(posts: Items) {
    let inside = json!({
        "best": {"sampler": {"shard_size": 1}, "aggs": {"n": {"value_count": {"field": "n"}}}},
        "none": {"terms": {"field": "k", "min_doc_count": 0}},
        "some": {"filter": {"term": {"k": "y"}}, "aggs": {"up": {"parent": {"type": "a"}}}},
        "auto": {"auto_date_histogram": {"field": "gone"}},
        "wide": {"variable_width_histogram": {"field": "n", "buckets": 1}, "aggs": {"v": {"children": {"type": "v"}}}},
    });
    let body = json!({
        "size": 0, "query": {"term": {"_id": "q1"}},
        "aggs": {"x": {"children": {"type": "a"}, "aggs": inside}},
    });

    let shown = &aggregated(&posts, &body)["x"];

    assert_eq!(shown["doc_count"], 2);
    assert_eq!(shown["best"], json!({"doc_count": 1, "n": {"value": 1}}));
    assert_eq!(shown["none"]["buckets"].as_array().unwrap().len(), 2);
    assert_eq!(
        shown["some"],
        json!({"doc_count": 1, "up": {"doc_count": 1}})
    );
    assert_eq!(shown["wide"]["buckets"][0]["v"], json!({"doc_count": 1}));
}

/// Neither objects have relatives, nor do documents without a relation.
#[rstest]
fn objects_have_no_relatives(posts: Items) {
    let children =
        json!({"x": {"children": {"type": "a"}, "aggs": {"n": {"max": {"field": "n"}}}}});
    let list = json!({"nested": {"path": "list"}, "aggs": {
        "x": children["x"], "back": {"reverse_nested": {}, "aggs": children},
    }});
    let body = json!({"size": 0, "aggs": {"list": list}});
    let inner = json!({"has_child": {"type": "a", "query": {"match_all": {}}}});
    let query = json!({"nested": {"path": "list", "query": inner}});

    let shown = &aggregated(&posts, &body)["list"];

    let none = json!({"doc_count": 0, "n": {"value": null}});
    assert_eq!(
        *shown,
        json!({"doc_count": 2, "x": none, "back": {"doc_count": 1, "x": none}})
    );
    assert_eq!(posts.ids(&json!({"query": query})), Vec::<String>::new());
}

/// The bucket of a `top_hits` holds the relatives of what the search aggregated: its least score and the filter of an alias
/// count.
#[rstest]
#[case::every(json!({}), None, &["a1", "a2", "a3"])]
#[case::a_query(json!({"query": {"term": {"k": "y"}}}), None, &["a3"])]
#[case::a_least_score(json!({"query": {"function_score": {"field_value_factor": {"field": "n"}}}, "min_score": 15}), None, &["a3"])]
#[case::an_alias(json!({}), Some("q1"), &["a1", "a2"])]
fn hits_of_relatives(
    posts: Items,
    #[case] mut body: Value,
    #[case] only: Option<&str>,
    #[case] expected: &[&str],
) {
    let top = json!({"top": {"top_hits": {"size": 9, "sort": ["n"]}}});
    body["aggs"] = json!({"x": {"children": {"type": "a"}, "aggs": top}});
    let node = json_tree::parse(&body.to_string()).unwrap();
    let mut asked = request::search(Some(&node), None, None).unwrap();
    if let Some(id) = only {
        let values = vec![id.to_owned()];
        asked
            .filters
            .insert("items".to_owned(), query::Query::Ids { values, boost: 1.0 });
    }

    let found = search(&posts.targets(), &asked).unwrap();

    let shown = &found.aggregations.unwrap()["x"];
    let hits = shown["top"]["hits"]["hits"].as_array().unwrap();
    let ids: Vec<&str> = hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, expected);
    assert_eq!(shown["doc_count"], expected.len());
}

/// Buckets that become one lead to the relatives of them all.
#[test]
fn merged_buckets_lead_to_all_their_relatives() {
    let items = empty();
    for number in 0..40 {
        let id = format!("q{number}");
        let when = format!("20{:02}-01-01", number + 10);
        items.put(&id, &json!({"j": "q", "when": when}));
        items.put(
            &format!("a{number}"),
            &json!({"j": child("a", &id), "n": 1}),
        );
        if number % 10 == 0 {
            items.engine.refresh("items").unwrap();
        }
    }
    items.engine.refresh("items").unwrap();
    let sum = json!({"n": {"sum": {"field": "n"}}});
    let body = json!({"size": 0, "aggs": {"by": {
        "auto_date_histogram": {"field": "when", "buckets": 1},
        "aggs": {"x": {"children": {"type": "a"}, "aggs": sum}},
    }}});

    let shown = aggregated(&items, &body);

    let buckets = shown["by"]["buckets"].as_array().unwrap();
    assert_eq!(buckets.len(), 1);
    assert_eq!(
        buckets[0]["x"],
        json!({"doc_count": 40, "n": {"value": 40.0}})
    );
}

/// Each shard may have buckets the others have not.
#[rstest]
fn buckets_of_several_shards_become_one(posts: Items) {
    let other = empty();
    other.put("q9", &json!({"j": "q", "k": "w"}));
    other.put("a8", &json!({"j": child("a", "q9"), "k": "y", "n": 8}));
    other.put("a9", &json!({"j": child("a", "q9"), "k": "y", "n": 9}));
    other.engine.refresh("items").unwrap();
    let mut targets = posts.targets();
    targets.extend(other.targets());
    let sum = json!({"n": {"sum": {"field": "n"}}});
    let body = json!({"size": 0, "aggs": {"k": {
        "terms": {"field": "k", "order": {"_key": "asc"}},
        "aggs": {"x": {"children": {"type": "a"}, "aggs": sum}},
    }}});
    let node = json_tree::parse(&body.to_string()).unwrap();
    let asked = request::search(Some(&node), None, None).unwrap();

    let found = search(&targets, &asked).unwrap();

    assert_eq!(
        found.aggregations.unwrap()["k"]["buckets"],
        json!([
            {"key": "w", "doc_count": 1, "x": {"doc_count": 2, "n": {"value": 17.0}}},
            {"key": "x", "doc_count": 5, "x": {"doc_count": 2, "n": {"value": 3.0}}},
            {"key": "y", "doc_count": 6, "x": {"doc_count": 1, "n": {"value": 3.0}}},
        ])
    );
}
