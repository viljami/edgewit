//! Queries for text that positions answer (ADR 0274, 0276) find and score what reading `_source` does.

use std::collections::BTreeMap;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{Index, index};
use crate::{
    json_tree,
    search::{
        self,
        compile::Context,
        nested::{Nested, aligned, objects},
        query::Query,
        request,
    },
};

/// Numbers that look random and are the same each time.
pub(super) struct Dice(pub(super) u64);

impl Dice {
    pub(super) fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % sides
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.roll(from.len())]
    }

    fn text(&mut self) -> String {
        let words: Vec<&str> = (0..self.roll(9)).map(|_| *self.pick(&WORDS)).collect();
        words.join(" ")
    }
}

const WORDS: [&str; 6] = ["red", "oak", "lamp", "desk", "red", "shade"];

/// Documents whose objects have one text, several, an empty one or none; one has more objects than are told apart.
fn documents() -> Vec<Value> {
    let mut dice = Dice(7);
    (0..150)
        .map(|number| {
            let count = if number == 9 { 70 } else { dice.roll(5) };
            let objects = (0..count).map(|_| {
                let mut object = json!({"p": dice.roll(4)});
                match dice.roll(6) {
                    0 => {}
                    1 => object["x"] = json!([dice.text(), dice.text()]),
                    2 => object["x"] = json!(""),
                    _ => object["x"] = json!(dice.text()),
                }
                object
            });
            json!({"c": objects.collect::<Vec<_>>()})
        })
        .collect()
}

#[fixture]
fn texts() -> Index {
    index(&documents())
}

fn leaf(dice: &mut Dice) -> Value {
    let boost = *dice.pick(&[1.0, 1.0, 2.5]);
    match dice.roll(6) {
        0 => json!({"term": {"c.x": {"value": dice.pick(&WORDS), "boost": boost}}}),
        1 => {
            json!({"match_phrase": {"c.x": {"query": format!("{} {}", dice.pick(&WORDS), dice.pick(&WORDS)), "boost": boost}}})
        }
        2 => json!({"match_phrase": {"c.x": {"query": dice.text(), "slop": 2}}}),
        3 => json!({"range": {"c.p": {"gte": dice.roll(4)}}}),
        4 => json!({"match": {"c.x": {"query": dice.text(), "operator": "and"}}}),
        _ => {
            json!({"match": {"c.x": {"query": dice.text(), "boost": boost, "minimum_should_match": *dice.pick(&["1", "2", "60%"])}}})
        }
    }
}

fn query(dice: &mut Dice) -> Value {
    if dice.roll(3) == 0 {
        return leaf(dice);
    }
    let mut bool = json!({});
    for (kind, most) in [("must", 2), ("filter", 2), ("should", 3), ("must_not", 2)] {
        let clauses: Vec<Value> = (0..dice.roll(most + 1)).map(|_| leaf(dice)).collect();
        if !clauses.is_empty() {
            bool[kind] = json!(clauses);
        }
    }
    bool["boost"] = json!(*dice.pick(&[1.0, 1.0, 0.7]));
    json!({ "bool": bool })
}

/// The ids and scores of what `query` finds, with the statistics of every shard or of this one, which are the same.
pub(super) fn scored(index: &Index, query: &Value, dfs: bool) -> Vec<(String, f64)> {
    let body = json!({"size": 1000, "query": query, "sort": ["_doc"], "track_scores": true});
    let node = json_tree::parse(&body.to_string()).unwrap();
    let mut request = request::search(Some(&node), None, None).unwrap();
    request.dfs = dfs;
    let (targets, _) = index.engine.search_targets("a").unwrap();
    let hits = search::search(&targets, &request).unwrap().hits;
    hits.iter()
        .map(|hit| {
            (
                hit["_id"].as_str().unwrap().to_owned(),
                hit["_score"].as_f64().unwrap(),
            )
        })
        .collect()
}

/// The ids and scores of `query` on each object, joined as `mode` says.
pub(super) fn found(index: &Index, query: &Value, mode: &str) -> Vec<(String, f64)> {
    let nested = json!({"nested": {"path": "c", "score_mode": mode, "query": query}});
    scored(index, &nested, true)
}

/// Each object weighs as a document of its own, whose words are counted.
#[rstest]
fn objects_score_as_documents_do(texts: Index, #[values(false, true)] dfs: bool) {
    let mut owners = Vec::new();
    let mut objects = Vec::new();
    for (owner, document) in documents().iter().enumerate() {
        for object in document["c"].as_array().unwrap() {
            owners.push(owner.to_string());
            objects.push(object.clone());
        }
    }
    let alone = index(&objects);
    let mut dice = Dice(3);
    for _ in 0..120 {
        let query = query(&mut dice);
        let mut expected: BTreeMap<String, f64> = BTreeMap::new();
        let own = serde_json::from_str::<Value>(&query.to_string().replace("c.", "")).unwrap();
        for (object, score) in scored(&alone, &own, dfs) {
            let best = expected
                .entry(owners[object.parse::<usize>().unwrap()].clone())
                .or_default();
            *best = best.max(score);
        }
        let nested = json!({"nested": {"path": "c", "score_mode": "max", "query": query}});
        let told: BTreeMap<String, f64> = scored(&texts, &nested, dfs).into_iter().collect();
        assert!(told.keys().eq(expected.keys()), "{query}");
        for (id, score) in &told {
            let expected = expected[id];
            assert!(
                (score - expected).abs() <= expected * 2.5e-7,
                "{score} is not {expected}: {query}"
            );
        }
    }
}

#[rstest]
fn positions_tell_what_objects_do(
    texts: Index,
    #[values("avg", "sum", "min", "max", "none")] mode: &str,
) {
    let mut dice = Dice(u64::from(mode.as_bytes()[1]));
    for _ in 0..80 {
        let query = query(&mut dice);
        // Its score, by a query that is left to `_source`.
        let read = json!({"function_score": {"query": query, "min_score": 0}});
        let told = found(&texts, &query, mode);
        let read = found(&texts, &read, mode);
        assert_eq!(told.len(), read.len(), "{query}");
        for ((id, score), (other, expected)) in told.iter().zip(&read) {
            assert_eq!(id, other, "{query}");
            // Lucene merges clauses that ask the same, which rounds their sum elsewhere.
            assert!(
                (score - expected).abs() <= expected * 2.5e-7,
                "{score} is not {expected}: {query}"
            );
        }
    }
}

/// The words of a `match` are added up with the clauses around it, to the last digit.
#[rstest]
#[case::any_word(json!({"should": [{"match": {"c.x": "red oak lamp"}}, {"term": {"c.x": "desk"}}, {"range": {"c.p": {"gte": 1}}}]}))]
#[case::every_word(json!({"must": [{"match": {"c.x": {"query": "red oak lamp", "operator": "and"}}}, {"term": {"c.x": "desk"}}]}))]
#[case::inner(json!({"must": [{"bool": {"must": [{"term": {"c.x": "red"}}, {"term": {"c.x": "oak"}}]}}, {"term": {"c.x": "desk"}}]}))]
#[case::inner_any(json!({"should": [{"bool": {"should": [{"term": {"c.x": "red"}}, {"term": {"c.x": "oak"}}]}}, {"term": {"c.x": "desk"}}]}))]
#[case::both(json!({"must": [{"match": {"c.x": "red oak"}}], "should": [{"term": {"c.x": "desk"}}, {"term": {"c.x": "lamp"}}]}))]
fn sums_are_rounded_alike(texts: Index, #[case] bool: Value) {
    let query = json!({ "bool": bool });
    let read = json!({"function_score": {"query": query, "min_score": 0}});
    let told = found(&texts, &query, "sum");
    assert!(told.len() > 5, "{told:?}");
    assert_eq!(told, found(&texts, &read, "sum"));
}

/// How many documents `query` finds from columns alone, and of how many it must read the objects.
pub(super) fn told(index: &Index, query: &Value) -> Option<(usize, usize)> {
    asked(index, ("c", query), false)
}

/// [`told`] of a query whose scores count.
pub(super) fn scores_from_columns(index: &Index, query: &Value) -> Option<(usize, usize)> {
    asked(index, ("c", query), true)
}

/// The query `query` on the objects at `path`.
pub(super) fn nested(path: &str, query: &Value) -> Nested {
    let body = json!({"query": {"nested": {"path": path, "query": query}}});
    let node = json_tree::parse(&body.to_string());
    let request = request::search(Some(&node.unwrap()), None, None).unwrap();
    let Query::Nested(nested) = request.query else {
        panic!("no nested query");
    };
    nested
}

/// [`told`] of a query on the objects of a field.
pub(super) fn asked(
    index: &Index,
    (path, query): (&str, &Value),
    is_scored: bool,
) -> Option<(usize, usize)> {
    let nested = &nested(path, query);
    let (targets, _) = index.engine.search_targets("a").unwrap();
    let (meta, shard) = &targets[0];
    let searcher = shard.searcher();
    let ctx = Context::of((meta, shard), &searcher, 0);
    let plan = aligned::plan(&ctx, nested, is_scored)?;
    let parents = objects::parents(&ctx, nested).unwrap();
    let told = plan.answer(&ctx, nested, &parents).unwrap();
    Some((told.matches.len(), told.unread.len()))
}

#[rstest]
#[case::word(json!({"match": {"c.x": "oak"}}), Some((2, 0)))]
#[case::phrase(json!({"match_phrase": {"c.x": "oak lamp"}}), Some((1, 0)))]
#[case::over_two_objects(json!({"match_phrase": {"c.x": {"query": "lamp desk", "slop": 500}}}), Some((0, 0)))]
#[case::over_two_texts(json!({"match_phrase": {"c.x": {"query": "desk shade", "slop": 500}}}), Some((1, 0)))]
#[case::beside_a_number(json!({"bool": {"must": [{"match": {"c.x": "desk"}}, {"term": {"c.p": 1}}]}}), Some((1, 0)))]
#[case::without_a_word(json!({"bool": {"filter": {"term": {"c.p": 1}}, "must_not": {"match": {"c.x": "oak"}}}}), Some((2, 0)))]
#[case::words_kept_once(json!({"match": {"c.once": "oak"}}), Some((0, 1)))]
#[case::words_without_a_place(json!({"match": {"c.counted": "oak"}}), Some((1, 0)))]
fn no_source_is_read(#[case] query: Value, #[case] expected: Option<(usize, usize)>) {
    let index = index(&[
        json!({"c": [{"x": "oak lamp", "p": 0}, {"x": ["desk", "shade"], "p": 1}]}),
        json!({"c": {"x": "Oak", "p": 1}}),
        json!({"c": {"p": 1, "once": "oak", "counted": "red oak"}}),
    ]);
    assert_eq!(told(&index, &query), expected);
}

/// A query keeps 64 bits, one for each object.
#[rstest]
#[case::as_many(64, (1, 0))]
#[case::too_many(65, (0, 1))]
fn objects_past_the_bits_are_read(#[case] objects: usize, #[case] expected: (usize, usize)) {
    let mut list = vec![json!({"x": "a"}); objects];
    list[objects - 1] = json!({"x": "b"});
    let index = index(&[json!({ "c": list })]);
    assert_eq!(
        told(&index, &json!({"match": {"c.x": "b"}})),
        Some(expected)
    );
}

/// The objects that hold the words are the inner hits.
#[test]
fn inner_hits_are_found_by_position() {
    let index = index(&[
        json!({"c": [{"x": "oak"}, {"x": "lamp"}, {"x": "red oak"}]}),
        json!({"c": [{"p": 1}, {"x": "oak lamp"}]}),
    ]);
    let nested =
        json!({"path": "c", "query": {"match": {"c.x": "oak"}}, "inner_hits": {"sort": ["_doc"]}});
    let body = json!({"query": {"nested": nested}, "sort": ["_doc"]});
    assert_eq!(index.hits(&body), "0: 0 2\n1: 1\n");
}

/// A dotted name gives a value that is in none of the objects of the list beside it.
#[test]
fn a_value_beside_the_objects_is_read() {
    let index = index(&[json!({"c.x": "oak", "c": [{"x": "lamp"}]})]);
    assert_eq!(
        told(&index, &json!({"match": {"c.x": "lamp"}})),
        Some((0, 1))
    );
}
