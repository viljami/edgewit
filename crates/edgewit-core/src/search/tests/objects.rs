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
    let places = [json!("1,2"), json!([3, 4]), json!({"lat": -5, "lon": 60})];
    object["g"] = match numbers.below(6) {
        0 if is_odd => json!([places[0], places[1]]),
        1 if is_odd => Value::Null,
        _ => numbers.one(&places).clone(),
    };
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
            "g": {"type": "geo_point"},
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

/// The ids and sort values of every document, sorted by `field` of the objects that `filter` finds.
fn sorted(items: &Items, field: &str, entry: &Value, filter: &Value) -> Vec<(String, String)> {
    let mut entry = entry.clone();
    entry["nested"]["path"] = "o".into();
    entry["nested"]["filter"] = filter.clone();
    if field == "g" {
        entry["o.g"] = json!(["0,0", "-4,50"]);
    }
    let name = if field == "g" {
        "_geo_distance".to_owned()
    } else {
        format!("o.{field}")
    };
    let sort = json!([{name: entry}, "_doc"]);
    let hits = items.search(&json!({"size": DOCUMENTS, "sort": sort}));
    let shown = hits.unwrap().hits.into_iter();
    shown
        .map(|hit| (hit["_id"].to_string(), hit["sort"][0].to_string()))
        .collect()
}

#[rstest]
fn columns_sort_as_the_objects_do(
    orders: Items,
    #[values("k", "n", "d", "u", "at", "b", "ip", "g")] field: &str,
    #[values("asc", "desc")] order: &str,
) {
    let mut numbers = Numbers(11);
    let mut some = 0;
    for _ in 0..40 {
        let filter = query(&mut numbers, 2);
        let mode = match field {
            "k" | "ip" => *numbers.one(&["min", "max"]),
            "g" => *numbers.one(&["min", "max", "avg"]),
            _ => *numbers.one(&["min", "max", "sum", "avg"]),
        };
        let mut entry = json!({"order": order, "mode": mode});
        if numbers.below(3) == 0 {
            entry["nested"] = json!({"max_children": 2});
        }
        let read = json!({"dis_max": {"queries": [filter]}});
        let read = sorted(&orders, field, &entry, &read);
        let kinds: std::collections::BTreeSet<_> = read.iter().map(|(_, value)| value).collect();
        some += usize::from(kinds.len() > 1);
        assert_eq!(sorted(&orders, field, &entry, &filter), read, "{filter}");
    }
    assert!(some > 5, "{some} filters leave more than one value");
}

/// A document sorts by the values of the objects that count alone, however many it has.
#[rstest]
#[case::every(json!({"path": "o"}), "min", &[1, 2, 4])]
#[case::filtered(json!({"path": "o", "filter": {"term": {"o.k": "a"}}}), "min", &[1, 4, 4])]
#[case::sum(json!({"path": "o", "filter": {"term": {"o.k": "a"}}}), "sum", &[5, 9, 12])]
#[case::sum_of_every(json!({"path": "o"}), "sum", &[6, 9, 14])]
#[case::first(json!({"path": "o", "max_children": 1}), "max", &[1, 5, 8])]
#[case::first_two(json!({"path": "o", "max_children": 2}), "max", &[4, 5, 8])]
#[case::none(json!({"path": "o", "max_children": 0}), "max", &[i64::MAX, i64::MAX, i64::MAX])]
#[case::first_two_filtered(json!({"path": "o", "max_children": 2, "filter": {"term": {"o.k": "a"}}}), "sum", &[5, 9, 12])]
#[case::of_no_level(json!({"path": "o", "nested": {}}), "sum", &[6, 9, 14])]
fn objects_that_count(#[case] nested: Value, #[case] mode: &str, #[case] expected: &[i64]) {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(
        &json!({"properties": {"o": {"type": "nested", "properties": {
            "k": {"type": "keyword"}, "n": {"type": "long"},
        }}}}),
    )
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    items.put(
        "5",
        &json!({"o": [{"k": "b", "n": 1}, {"k": "a"}, {"k": "a", "n": 4}, {"k": "a", "n": 1}]}),
    );
    items.put("9", &json!({"o": [{"k": "a", "n": 5}, {"k": "a", "n": 4}]}));
    items.put(
        "14",
        &json!({"o": [{"k": "a", "n": 8}, {"k": "b", "n": 2}, {"k": "a", "n": 4}]}),
    );
    items.engine.refresh("items").unwrap();
    let sort = json!([{"o.n": {"mode": mode, "nested": nested}}]);
    let hits = items.search(&json!({ "sort": sort })).unwrap().hits;
    let values: Vec<i64> = hits
        .iter()
        .map(|hit| hit["sort"][0].as_i64().unwrap())
        .collect();
    assert_eq!(values, expected);
}
