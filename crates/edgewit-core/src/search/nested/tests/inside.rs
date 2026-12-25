//! Objects in objects: columns find and score what reading `_source` does (ADR 0281).

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tantivy::DocAddress;

use super::{
    Index,
    by_object::{Dice, asked, nested, scored},
    columns::some,
    index,
};
use crate::{
    restrict::Restriction,
    search::{compile::Context, nested::aligned::down::down},
    shard::Change,
};

/// Up to four objects, each with up to two values of a field and up to four objects in it; one document has more than are
/// told apart by bits.
#[fixture]
fn random() -> Index {
    let mut dice = Dice(31);
    let documents = (0..200).map(|number| {
        let objects = (0..dice.roll(5)).map(|_| {
            let count = if number == 9 { 40 } else { dice.roll(5) };
            let inside = (0..count).map(|_| {
                let mut object = object(&mut dice);
                let last = (0..dice.roll(3)).map(|_| json!({"p": dice.roll(4)}));
                object["last"] = last.collect();
                object
            });
            let inside: Vec<Value> = inside.collect();
            let mut object = object(&mut dice);
            object["in"] = json!(inside);
            object
        });
        let objects: Vec<Value> = objects.collect();
        json!({ "n": number, "c": objects })
    });
    let documents: Vec<Value> = documents.collect();
    index(&documents)
}

fn object(dice: &mut Dice) -> Value {
    let words = [json!("red"), json!("rod"), json!("red oak"), json!("oak")];
    let numbers = [json!(1), json!(2), json!(3)];
    let (k, p) = (some(dice, &words), some(dice, &numbers));
    json!({"k": k, "p": p, "x": some(dice, &words)})
}

/// `query` on the objects at `path` finds and scores from columns what it does from `_source`.
fn same(index: &Index, path: &str, query: &Value) {
    let read = json!({"function_score": {"query": query, "min_score": 0}});
    for mode in ["sum", "none"] {
        let found = |query: &Value| {
            let nested = json!({"path": path, "score_mode": mode, "query": query});
            scored(index, &json!({ "nested": nested }), true)
        };
        let (told, read) = (found(query), found(&read));
        assert!(told.len() > 5, "{}", told.len());
        let ids = |found: &[(String, f64)]| found.iter().map(|(id, _)| id.clone()).collect();
        let (told_ids, read_ids): (Vec<_>, Vec<_>) = (ids(&told), ids(&read));
        assert_eq!(told_ids, read_ids);
        for ((id, score), (_, expected)) in told.iter().zip(&read) {
            let difference = (score - expected).abs();
            assert!(
                difference <= expected * 3e-7,
                "{id}: {score} is not {expected}"
            );
        }
    }
    // The document with the most objects is the only one that may be read.
    let (found, unread) = asked(index, (path, query), true).unwrap();
    assert!(found > 5 && unread <= 1, "{found} {unread}");
}

#[rstest]
#[case::every(json!({"match_all": {}}))]
#[case::one_value(json!({"range": {"c.in.p": {"gte": 2}}}))]
#[case::two_values(json!({"bool": {"must": [{"term": {"c.in.k": "red"}}, {"term": {"c.in.p": 2}}]}}))]
#[case::without(json!({"bool": {"must_not": {"exists": {"field": "c.in.k"}}}}))]
#[case::word(json!({"match": {"c.in.x": "red oak"}}))]
#[case::phrase(json!({"bool": {"must": [{"match_phrase": {"c.in.x": "red oak"}}, {"term": {"c.in.p": 1}}]}}))]
#[case::function(json!({"function_score": {"query": {"match": {"c.in.x": "oak"}}, "field_value_factor": {"field": "c.in.p", "missing": 1}}}))]
fn objects_in_objects_are_told_apart(random: Index, #[case] query: Value) {
    same(&random, "c.in", &query);
}

fn inside(path: &str, mode: &str, query: &Value) -> Value {
    json!({"nested": {"path": path, "score_mode": mode, "query": query, "boost": 1.5}})
}

#[rstest]
#[case::every(json!({"match_all": {}}))]
#[case::value(json!({"term": {"c.in.k": "red"}}))]
#[case::two_values(json!({"bool": {"must": [{"term": {"c.in.k": "red"}}, {"term": {"c.in.p": 2}}]}}))]
#[case::word(json!({"match": {"c.in.x": "red oak"}}))]
#[case::words(json!({"query_string": {"query": "red OR oak", "default_field": "c.in.x"}}))]
#[case::function(json!({"function_score": {"field_value_factor": {"field": "c.in.p", "missing": 1}}}))]
#[case::last(json!({"bool": {
    "must": {"nested": {"path": "c.in.last", "query": {"range": {"c.in.last.p": {"gte": 2}}}}},
    "filter": {"term": {"c.in.k": "red"}},
}}))]
fn objects_are_found_by_those_in_them(
    random: Index,
    #[case] query: Value,
    #[values("avg", "sum", "min", "max", "none")] mode: &str,
) {
    let inside = inside("c.in", mode, &query);
    same(&random, "c", &inside);
    let own = json!({"match": {"c.x": "oak"}});
    for bool in [
        json!({"must": [own, inside]}),
        json!({"filter": [own, inside]}),
        json!({"should": [own, inside, {"term": {"c.p": 1}}], "boost": 2}),
        json!({"must": own, "must_not": inside}),
    ] {
        same(&random, "c", &json!({ "bool": bool }));
    }
}

/// A `nested` query may pass over a field of objects.
#[rstest]
#[case::number(json!({"term": {"c.in.last.p": 3}}))]
#[case::every(json!({"match_all": {}}))]
fn objects_two_fields_down_are_told_apart(random: Index, #[case] query: Value) {
    same(&random, "c", &inside("c.in.last", "sum", &query));
    same(&random, "c.in.last", &query);
}

/// A sort takes the values of objects that match, in objects that match.
#[rstest]
#[case::inside(json!({"path": "c", "nested": {"path": "c.in"}}))]
#[case::both_match(json!({"path": "c", "filter": {"term": {"c.k": "red"}}, "nested": {"path": "c.in", "filter": {"term": {"c.in.k": "oak"}}}}))]
#[case::direct(json!({"path": "c.in", "filter": {"term": {"c.in.k": "oak"}}}))]
#[case::the_first(json!({"path": "c", "max_children": 2, "filter": {"term": {"c.k": "red"}}, "nested": {"path": "c.in"}}))]
fn a_sort_goes_from_objects_to_objects(random: Index, #[case] nested: Value) {
    let sort = json!({"c.in.p": {"order": "desc", "mode": "sum", "nested": nested}});
    let body = json!({"size": 300, "sort": [sort, {"n": "asc"}]});
    let reading = Restriction::new(Vec::new(), &[vec!["*".to_owned()]]);
    let hits = random.search(&body, Restriction::default()).hits;
    assert_eq!(hits, random.search(&body, reading).hits);
    assert_ne!(hits[0]["sort"][0], hits[40]["sort"][0]);
}

/// Each object meets the conditions alone, by the objects in it.
#[rstest]
#[case::in_one(json!({"bool": {"must": [{"term": {"c.k": "a"}}, inside("c.in", "avg", &json!({"term": {"c.in.p": 1}}))]}}), Some((1, 0)))]
#[case::in_none(json!({"bool": {"must_not": inside("c.in", "avg", &json!({"match_all": {}}))}}), Some((1, 0)))]
#[case::two_in_one(json!({"bool": {"must": [
    inside("c.in", "avg", &json!({"term": {"c.in.p": 1}})),
    inside("c.in", "avg", &json!({"term": {"c.in.p": 2}})),
]}}), Some((1, 0)))]
#[case::words_kept_once(inside("c.in", "avg", &json!({"match": {"c.in.once": "red"}})), None)]
#[case::unmapped(json!({"nested": {"path": "c.none", "ignore_unmapped": true, "query": {"match_all": {}}}}), None)]
#[case::not_inside(json!({"nested": {"path": "c", "query": {"match_all": {}}}}), None)]
#[case::field_of_those_around(inside("c.in", "avg", &json!({"term": {"c.k": "a"}})), None)]
fn no_source_is_read(#[case] query: Value, #[case] expected: Option<(usize, usize)>) {
    let index = index(&[
        json!({"c": [{"k": "a", "in": [{"p": 1}, {"p": 2}]}, {"k": "b"}]}),
        json!({"c": [{"k": "a", "in": {"p": 2}}, {"k": "b", "in": {"p": 1}}]}),
        json!({"c": {"k": "a", "in": {"once": "red"}}}),
        json!({"c": []}),
    ]);
    assert_eq!(asked(&index, ("c", &query), true), expected);
}

/// A dotted name gives an object that is in none of the field around it, so all are read.
#[test]
fn an_object_outside_is_read() {
    let index = index(&[
        json!({"c": [{"in": {"p": 1}}, {}], "c.in": {"p": 1}}),
        json!({"c": [{"in": {"p": 1}}, {}]}),
    ]);
    let query = json!({"term": {"c.in.p": 1}});
    assert_eq!(asked(&index, ("c.in", &query), false), Some((0, 2)));
    let query = inside("c.in", "none", &query);
    assert_eq!(asked(&index, ("c", &query), false), Some((0, 2)));
}

/// Steps from objects to those in them are taken in each segment, without reading a document.
#[test]
fn steps_go_down_in_every_segment() {
    let documents = [
        json!({"c": [{"k": "a", "in": [{"p": 1}, {"p": 2}]}, {"k": "b", "in": {"p": 1}}]}),
        json!({"c": [{"k": "b", "in": {"p": 1}}, {"k": "a", "in": [{"p": 2}, {"p": 1}]}]}),
    ];
    let index = index(&documents);
    let (_, shard) = index.engine.index_for("a", "2").unwrap();
    let source = documents[1].to_string();
    shard.write("2", |_| Ok(Change::Index(source))).unwrap();
    index.engine.refresh("a").unwrap();
    let steps = [
        ("c", json!({"term": {"c.k": "a"}})),
        ("c.in", json!({"term": {"c.in.p": 1}})),
    ];
    let steps = steps.map(|(path, query)| nested(path, &query));
    let (targets, _) = index.engine.search_targets("a").unwrap();
    let (meta, shard) = &targets[0];
    let searcher = shard.searcher();
    let ctx = Context::of((meta, shard), &searcher, 0);
    let parents = [(0, 0), (0, 1), (1, 0)].map(|(segment, doc)| DocAddress::new(segment, doc));
    let (found, unread) = down(&ctx, &steps, &parents).unwrap().unwrap();
    let places: Vec<u64> = found.iter().map(|(_, places)| *places).collect();
    assert_eq!((places, unread), (vec![0b001, 0b100, 0b100], Vec::new()));
}
