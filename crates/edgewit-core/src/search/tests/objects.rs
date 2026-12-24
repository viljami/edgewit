//! `nested` queries that columns answer (ADR 0219), against the same ones run on the objects that `_source` holds.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

const DOCUMENTS: usize = 120;

/// Numbers that look random and are the same in each run.
struct Numbers(usize);

impl Numbers {
    fn below(&mut self, end: usize) -> usize {
        self.0 = (self.0 * 421 + 1663) % 7875;
        self.0 / 7 % end
    }

    fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

/// The values of each field: few, so that objects share them.
fn values(field: &str) -> Vec<Value> {
    let values = match field {
        "k" => json!(["a", "b", "B", "ba", "c"]),
        "n" => json!([-1, 0, 2, 3]),
        "d" => json!([0, 0.5, 2, 2.5]),
        "u" => json!([1, 18_446_744_073_709_551_615_u64]),
        "at" => json!(["2024-01-01", "2024-01-31T10:00:00Z", "2025-06-01"]),
        "b" => json!([true, false]),
        _ => json!(["10.0.0.1", "10.0.1.7", "::1"]),
    };
    values.as_array().unwrap().clone()
}

const FIELDS: [&str; 7] = ["k", "n", "d", "u", "at", "b", "ip"];

/// An object with a value of most fields. In every fourth document some have two or none.
fn object(numbers: &mut Numbers, is_odd: bool) -> Value {
    let mut object = json!({});
    for field in FIELDS {
        let values = values(field);
        let value = numbers.one(&values).clone();
        object[field] = match numbers.below(6) {
            0 if is_odd => json!([value, numbers.one(&values)]),
            1 if is_odd => Value::Null,
            _ => value,
        };
    }
    object
}

#[fixture]
fn orders() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(
        &json!({"properties": {"o": {"type": "nested", "properties": {
            "k": {"type": "keyword"},
            "n": {"type": "long"},
            "d": {"type": "double"},
            "u": {"type": "unsigned_long"},
            "at": {"type": "date"},
            "b": {"type": "boolean"},
            "ip": {"type": "ip"},
            "none": {"type": "keyword"},
            "p": {"type": "nested", "properties": {"k": {"type": "keyword"}}},
        }}}}),
    )
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let mut numbers = Numbers(1);
    for id in 0..DOCUMENTS {
        let count = match id {
            7 => 64,
            8 => 65,
            _ => numbers.below(5),
        };
        let objects = (0..count).map(|_| object(&mut numbers, id % 4 == 0));
        let objects: Vec<Value> = objects.collect();
        items.put(&id.to_string(), &json!({ "o": objects }));
        if id == DOCUMENTS / 2 {
            items.engine.refresh("items").unwrap();
        }
    }
    items.engine.refresh("items").unwrap();
    items
}

fn leaf(numbers: &mut Numbers) -> Value {
    let field = *numbers.one(&FIELDS);
    let (path, values) = (format!("o.{field}"), values(field));
    let boost = *numbers.one(&[1.0, 0.3, 7.0]);
    let (one, other) = (numbers.one(&values).clone(), numbers.one(&values).clone());
    match numbers.below(6) {
        0 => json!({"terms": {path: [one, other], "boost": boost}}),
        1 => json!({"exists": {"field": path, "boost": boost}}),
        2 if field != "b" => json!({"range": {path: {"gt": one, "boost": boost}}}),
        3 if field != "b" => json!({"range": {path: {"gte": one, "lt": other}}}),
        4 => json!({"match_all": {"boost": boost}}),
        _ => json!({"term": {path: {"value": one, "boost": boost}}}),
    }
}

/// A `bool` of clauses, some of them `bool`s of their own.
fn query(numbers: &mut Numbers, depth: usize) -> Value {
    if depth == 0 || numbers.below(3) == 0 {
        return leaf(numbers);
    }
    let mut clauses = |most: usize| -> Vec<Value> {
        let count = numbers.below(most + 1);
        (0..count).map(|_| query(numbers, depth - 1)).collect()
    };
    let (must, filter, not, should) = (clauses(2), clauses(2), clauses(1), clauses(2));
    let mut bool = json!({"must": must, "filter": filter, "must_not": not, "should": should});
    match numbers.below(5) {
        0 => bool["boost"] = json!(1.7),
        1 => bool["minimum_should_match"] = json!(1),
        2 => return json!({"constant_score": {"filter": {"bool": bool}, "boost": 2.5}}),
        _ => {}
    }
    json!({ "bool": bool })
}

/// The ids and scores of the documents that `inner` finds.
fn found(items: &Items, inner: &Value, mode: &str) -> Vec<(String, String)> {
    let nested = json!({"path": "o", "query": inner, "score_mode": mode});
    let body = json!({"size": DOCUMENTS, "query": {"nested": nested}});
    let hits = items.search(&body).unwrap().hits;
    let shown = hits
        .iter()
        .map(|hit| (hit["_id"].to_string(), hit["_score"].to_string()));
    let mut shown: Vec<_> = shown.collect();
    shown.sort_by(|one, other| one.0.cmp(&other.0));
    shown
}

#[rstest]
fn columns_answer_as_the_objects_do(
    orders: Items,
    #[values("none", "avg", "sum", "max")] mode: &str,
) {
    let mut numbers = Numbers(5);
    let mut some = 0;
    for _ in 0..100 {
        let inner = query(&mut numbers, 2);
        // Columns do not answer a `dis_max`, which scores as its only query.
        let read = found(&orders, &json!({"dis_max": {"queries": [inner]}}), mode);
        some += usize::from((1..DOCUMENTS / 2).contains(&read.len()));
        assert_eq!(found(&orders, &inner, mode), read, "at first, {inner}");
        assert_eq!(found(&orders, &inner, mode), read, "known, {inner}");
    }
    assert!(some > 10, "{some} queries find a part of the documents");
}

/// Queries whose values lie in other objects, and those that only an object without a value can match.
#[rstest]
#[case::two_objects(json!({"bool": {"filter": [{"term": {"o.k": "a"}}, {"term": {"o.n": 2}}]}}), &["one"])]
#[case::the_other_object(json!({"bool": {"filter": [{"term": {"o.k": "a"}}], "must_not": [{"term": {"o.n": 2}}]}}), &["two"])]
#[case::no_value(json!({"bool": {"must_not": [{"exists": {"field": "o.none"}}]}}), &["bare", "one", "two"])]
#[case::never(json!({"bool": {"filter": [{"term": {"o.none": "a"}}, {"term": {"o.k": "a"}}]}}), &[])]
fn an_object_matches_alone(#[case] inner: Value, #[case] expected: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(
        &json!({"properties": {"o": {"type": "nested", "properties": {
            "k": {"type": "keyword"}, "n": {"type": "long"}, "none": {"type": "keyword"},
        }}}}),
    )
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    items.put(
        "one",
        &json!({"o": [{"k": "a", "n": 2}, {"k": "b", "n": 3}]}),
    );
    items.put(
        "two",
        &json!({"o": [{"k": "a", "n": 3}, {"k": "b", "n": 2}]}),
    );
    items.put("bare", &json!({"o": [{}]}));
    items.put("none", &json!({}));
    items.engine.refresh("items").unwrap();
    for _ in 0..2 {
        let ids: Vec<_> = found(&items, &inner, "avg")
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let expected: Vec<_> = expected.iter().map(|id| format!("\"{id}\"")).collect();
        assert_eq!(ids, expected);
    }
}
