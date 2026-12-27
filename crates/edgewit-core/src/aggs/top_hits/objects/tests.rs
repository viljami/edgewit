use rstest::rstest;

use super::*;
use crate::search::request;

fn asked(body: &Value) -> SearchRequest {
    let node = crate::json_tree::parse(&body.to_string()).unwrap();
    request::search(Some(&node), None, Some(3)).unwrap()
}

/// A document with a score and what it sorts by, whose objects sort by `objects`.
fn document(score: f64, bound: &Value, objects: &[Value]) -> Value {
    let objects: Vec<Value> = objects
        .iter()
        .enumerate()
        .map(|(offset, sort)| json!({"_id": "d", "_nested": {"field": "r", "offset": offset}, "sort": sort}))
        .collect();
    json!({
        "_index": "i", "_id": "d", "_score": score, "sort": bound,
        "inner_hits": {NAME: {"hits": {"hits": objects}}},
    })
}

fn sorts(shown: &Value) -> Vec<Value> {
    let hits = shown["hits"]["hits"].as_array().unwrap();
    hits.iter().map(|hit| hit["sort"].clone()).collect()
}

#[test]
fn the_best_of_all_documents_come_first() {
    let request = asked(&json!({"from": 1, "size": 2, "sort": [{"r.s": "asc"}]}));
    let mut pages = Pages::new(&request, |_| false);
    assert_eq!(pages.size, 3);
    let hits = vec![
        document(1.0, &json!([1, 0]), &[json!([1]), json!([4])]),
        document(1.0, &json!([2, 1]), &[json!([2]), json!([3])]),
        document(1.0, &json!([5, 2]), &[json!([5])]),
    ];
    assert!(!pages.take(hits, json!(1.0)));
    let shown = pages.shown(&json!(9));
    assert_eq!(sorts(&shown), [json!([2]), json!([3])]);
    assert_eq!(
        (&shown["hits"]["total"], &shown["hits"]["max_score"]),
        (&json!({"value": 9, "relation": "eq"}), &Value::Null)
    );
    assert_eq!(shown["hits"]["hits"][0]["_score"], Value::Null);
}

/// The first document can have the least of both values without an object that has both.
#[test]
fn more_documents_are_read_when_a_better_object_may_be_left() {
    let request = asked(&json!({"size": 1, "sort": ["r.s", "r.z"]}));
    let mut pages = Pages::new(&request, |_| false);
    let first = document(1.0, &json!([1, 0, 0]), &[json!([1, 9]), json!([2, 0])]);
    let second = document(1.0, &json!([1, 5, 1]), &[json!([1, 5])]);
    assert!(pages.take(vec![first.clone()], Value::Null));
    assert_eq!(pages.size, 8);
    assert!(!pages.take(vec![first, second], Value::Null));
    assert_eq!(sorts(&pages.shown(&json!(3))), [json!([1, 5])]);
}

#[test]
fn no_more_are_read_when_the_last_document_has_no_better_one() {
    let request = asked(&json!({"size": 1, "sort": ["r.s", "r.z"]}));
    let mut pages = Pages::new(&request, |_| false);
    let only = document(1.0, &json!([1, 9, 0]), &[json!([1, 9])]);
    assert!(!pages.take(vec![only], Value::Null));
}

#[test]
fn objects_have_the_score_of_their_document() {
    let request = asked(&json!({}));
    let mut pages = Pages::new(&request, |_| false);
    let mut hit = document(2.5, &Value::Null, &[Value::Null]);
    hit["_version"] = json!(4);
    assert!(!pages.take(vec![hit], json!(2.5)));
    let shown = pages.shown(&json!(1));
    let object = &shown["hits"]["hits"][0];
    assert_eq!(shown["hits"]["max_score"], 2.5);
    assert_eq!(
        (&object["_score"], &object["_version"]),
        (&json!(2.5), &json!(4))
    );
    assert_eq!(object.get("sort"), None);
}

#[test]
fn a_score_among_others_is_a_value() {
    let sort = json!([{"r.a": "asc"}, "_score", {"r.s": "desc"}]);
    let request = asked(&json!({"sort": sort, "track_scores": true}));
    let own: Vec<String> = of_objects(&request.sort)
        .into_iter()
        .map(|spec| spec.field)
        .collect();
    assert_eq!(own, ["r.a", "r.s"]);
    let mut pages = Pages::new(&request, |_| false);
    pages.take(
        vec![
            document(1.0, &json!(["x", 1.0, 5, 0]), &[json!(["x", 5])]),
            document(2.0, &json!(["x", 2.0, 3, 1]), &[json!(["x", 3])]),
        ],
        json!(2.0),
    );
    let shown = pages.shown(&json!(2));
    assert_eq!(sorts(&shown), [json!(["x", 2.0, 3]), json!(["x", 1.0, 5])]);
    assert_eq!(shown["hits"]["max_score"], 2.0);
}

#[rstest]
#[case::last(json!({"r.a": "asc"}), [json!("a"), json!("b"), Value::Null])]
#[case::last_descending(json!({"r.a": "desc"}), [json!("b"), json!("a"), Value::Null])]
#[case::first(json!({"r.a": {"missing": "_first"}}), [Value::Null, json!("a"), json!("b")])]
fn one_without_a_value_has_its_place(#[case] sort: Value, #[case] expected: [Value; 3]) {
    let request = asked(&json!({ "sort": sort }));
    let mut pages = Pages::new(&request, |_| false);
    let objects = [json!(["b"]), json!([null]), json!(["a"])];
    pages.take(vec![document(1.0, &json!(["a", 0]), &objects)], Value::Null);
    let expected = expected.map(|value| json!([value]));
    assert_eq!(sorts(&pages.shown(&json!(3))), expected);
}

#[rstest]
#[case::text(false, ["10.0.0.1", "9.0.0.1"])]
#[case::address(true, ["9.0.0.1", "10.0.0.1"])]
fn addresses_come_in_their_order(#[case] is_address: bool, #[case] expected: [&str; 2]) {
    let request = asked(&json!({"sort": ["r.i"]}));
    let mut pages = Pages::new(&request, |field| field == "r.i" && is_address);
    let objects = [json!(["10.0.0.1"]), json!(["9.0.0.1"])];
    pages.take(vec![document(1.0, &json!(["", 0]), &objects)], Value::Null);
    assert_eq!(
        sorts(&pages.shown(&json!(2))),
        expected.map(|ip| json!([ip]))
    );
}

/// Documents with equal values come in the order they were written in, whatever their other objects are.
#[test]
fn equal_objects_come_as_written() {
    let request = asked(&json!({"sort": ["r.s"]}));
    let mut pages = Pages::new(&request, |_| false);
    let mut later = document(1.0, &json!([1, 7]), &[json!([1]), json!([3])]);
    later["inner_hits"][NAME]["hits"]["hits"][1]["_id"] = json!("later");
    let mut earlier = document(1.0, &json!([3, 2]), &[json!([3])]);
    earlier["inner_hits"][NAME]["hits"]["hits"][0]["_id"] = json!("earlier");
    pages.take(vec![later, earlier], Value::Null);
    let shown = pages.shown(&json!(3));
    assert_eq!(
        (
            &shown["hits"]["hits"][1]["_id"],
            &shown["hits"]["hits"][2]["_id"]
        ),
        (&json!("earlier"), &json!("later"))
    );
}

#[rstest]
#[case::whole(json!(i64::MIN), json!(u64::MAX))]
#[case::near(json!(9_007_199_254_740_993_i64), json!(9_007_199_254_740_994_i64))]
#[case::mixed(json!(1), json!(1.5))]
fn numbers_compare_exactly(#[case] less: Value, #[case] more: Value) {
    assert_eq!(number(&less, &more), Ordering::Less);
    assert_eq!(number(&more, &less), Ordering::Greater);
}

/// With two values to sort by, a better object may be left, but not when every document was read, or as many as may be.
#[rstest]
#[case::every(json!({"size": 2, "sort": ["r.s", "r.z"]}), 1)]
#[case::the_most(json!({"from": 9_999, "size": 1, "sort": ["r.s", "r.z"]}), 10_000)]
fn no_more_documents_are_read(#[case] body: Value, #[case] count: usize) {
    let request = asked(&body);
    let mut pages = Pages::new(&request, |_| false);
    let one = document(1.0, &json!([1, 0, 0]), &[json!([1, 9])]);
    assert!(!pages.take(vec![one; count], Value::Null));
}

#[test]
fn a_document_that_shows_no_objects_is_none() {
    let request = asked(&json!({"size": 2}));
    let mut pages = Pages::new(&request, |_| false);
    pages.take(
        vec![json!({"_index": "i", "_id": "d", "_score": 1.0})],
        json!(1.0),
    );
    assert_eq!(pages.shown(&json!(0))["hits"]["hits"], json!([]));
}
