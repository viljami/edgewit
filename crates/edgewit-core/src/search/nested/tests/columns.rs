//! Queries on objects that columns tell apart (ADR 0278) find and score what reading `_source` does.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{
    Index,
    by_object::{Dice, told},
    index,
};
use crate::restrict::Restriction;

/// None, one or two of `values`.
pub(super) fn some(dice: &mut Dice, values: &[Value]) -> Value {
    let mut one = || values[dice.roll(values.len())].clone();
    let (first, second) = (one(), one());
    match dice.roll(5) {
        0 => Value::Null,
        1 => json!([first, second]),
        _ => first,
    }
}

/// Objects with no value of a field, one or two; one document has more than are told apart by bits.
#[fixture]
fn random() -> Index {
    let mut dice = Dice(5);
    let words = [json!("a"), json!("b"), json!("c")];
    let numbers = [json!(1), json!(2), json!(3), json!(4)];
    let documents = (0..200).map(|number| {
        let count = if number == 9 { 70 } else { dice.roll(5) };
        let objects = (0..count).map(|place| {
            let (k, p) = (some(&mut dice, &words), some(&mut dice, &numbers));
            json!({"k": k, "p": p, "x": some(&mut dice, &words), "place": place})
        });
        let objects: Vec<Value> = objects.collect();
        json!({ "n": number, "c": objects })
    });
    let documents: Vec<Value> = documents.collect();
    index(&documents)
}

#[rstest]
#[case::every(json!({"match_all": {}}))]
#[case::one(json!({"term": {"c.k": "a"}}))]
#[case::two(json!({"bool": {"must": [{"term": {"c.k": "a"}}, {"range": {"c.p": {"gte": 3}}}]}}))]
#[case::without(json!({"bool": {"must_not": {"exists": {"field": "c.p"}}}}))]
#[case::either(json!({"bool": {"should": [{"terms": {"c.k": ["b", "c"]}}, {"term": {"c.p": 4}}]}}))]
#[case::two_of_three(json!({"bool": {"should": [{"term": {"c.k": "a"}}, {"term": {"c.p": 4}}, {"range": {"c.p": {"gte": 3}}}], "minimum_should_match": 2}}))]
#[case::two_beside_another(json!({"bool": {"should": [{"term": {"c.k": "a"}}, {"bool": {"should": [{"term": {"c.k": "b"}}, {"term": {"c.p": 2}}, {"match": {"c.x": "a"}}], "minimum_should_match": 2}}]}}))]
#[case::beside_a_word(json!({"bool": {"must": {"match": {"c.x": "b"}}, "must_not": {"term": {"c.k": "a"}}}}))]
fn columns_tell_what_reading_does(
    random: Index,
    #[case] query: Value,
    #[values("avg", "none")] mode: &str,
) {
    let inner = json!({"sort": ["_doc"], "size": 100});
    let nested = json!({"path": "c", "query": query, "score_mode": mode, "inner_hits": inner});
    let body = json!({"query": {"nested": nested}, "size": 300, "sort": ["_score", {"n": "asc"}]});
    // The objects of who does not see every field are read, unless each has one value.
    let reading = Restriction::new(Vec::new(), &[vec!["*".to_owned()]]);
    let hits = random.search(&body, Restriction::default()).hits;
    assert!(hits.len() > 20, "{}", hits.len());
    assert_eq!(hits, random.search(&body, reading).hits);
    // The document with the most objects is the only one to be read.
    assert_eq!(told(&random, &query).unwrap().1, 1);
}

/// A sort takes the values of the objects that match, however many each has.
#[rstest]
#[case::least(json!({"c.p": {"order": "asc", "nested": {"path": "c"}}}))]
#[case::sum(json!({"c.p": {"order": "desc", "mode": "sum", "nested": {"path": "c"}}}))]
#[case::some(json!({"c.p": {"order": "desc", "nested": {"path": "c", "filter": {"term": {"c.k": "b"}}}}}))]
#[case::first(json!({"c.p": {"order": "asc", "mode": "avg", "nested": {"path": "c", "max_children": 2}}}))]
#[case::text(json!({"c.k": {"order": "desc", "nested": {"path": "c", "filter": {"range": {"c.p": {"lt": 3}}}}}}))]
fn a_sort_takes_the_values_of_objects(random: Index, #[case] sort: Value) {
    let body = json!({"size": 300, "sort": [sort, {"n": "asc"}]});
    let reading = Restriction::new(Vec::new(), &[vec!["*".to_owned()]]);
    let hits = random.search(&body, Restriction::default()).hits;
    assert_eq!(hits, random.search(&body, reading).hits);
    let first: Vec<&Value> = hits.iter().map(|hit| &hit["sort"][0]).take(150).collect();
    assert_ne!(first[0], first[149]);
}

/// Neither a value for every object nor one in any is needed.
#[rstest]
#[case::every(json!({"match_all": {}}), (3, 0))]
#[case::none(json!({"term": {"c.k": "z"}}), (0, 0))]
#[case::more_than_there_are(json!({"bool": {"should": [{"term": {"c.k": "a"}}], "minimum_should_match": 2}}), (0, 0))]
#[case::both_of_two(json!({"bool": {"should": [{"term": {"c.k": "a"}}, {"term": {"c.k": "b"}}], "minimum_should_match": 2}}), (1, 0))]
#[case::second_of_two(json!({"term": {"c.k": "b"}}), (1, 0))]
#[case::in_no_object(json!({"bool": {"must_not": {"exists": {"field": "c.k"}}}}), (2, 0))]
fn no_source_is_read(#[case] query: Value, #[case] expected: (usize, usize)) {
    let index = index(&[
        json!({"c": [{"k": ["a", "b"]}, {"p": 1}]}),
        json!({"c": [{}, {}]}),
        json!({"c": [{"k": "a"}]}),
        json!({"c": []}),
        json!({"n": 1}),
    ]);
    assert_eq!(told(&index, &query), Some(expected));
}

/// A segment with a value outside of all objects is read, unless each object has one value.
#[test]
fn a_value_outside_of_objects_is_not_taken_for_theirs() {
    let index = index(&[
        json!({"c.p": 1, "c": [{"p": 2}, {}]}),
        json!({"c": [{"p": 1}, {"p": 3}]}),
        json!({"c": [{"p": 1}, {}]}),
    ]);
    assert_eq!(told(&index, &json!({"term": {"c.p": 1}})), Some((1, 2)));
}

/// Each object is counted alone.
#[test]
fn enough_conditions_hold_in_one_object() {
    let index = index(&[
        json!({"c": [{"k": "a", "p": 1}, {"k": "a"}, {"k": "b", "p": 1}, {"k": ["a", "b"]}]}),
        json!({"c": [{"k": "a"}, {"p": 1}]}),
    ]);
    let should = json!([{"term": {"c.k": "a"}}, {"term": {"c.k": "b"}}, {"term": {"c.p": 1}}]);
    let query = json!({"bool": {"should": should, "minimum_should_match": 2}});
    let inner = json!({"sort": ["_doc"], "size": 10});
    let nested = json!({"path": "c", "query": query, "inner_hits": inner});
    let body = json!({"query": {"nested": nested}});
    assert_eq!(index.hits(&body), "0: 0 2 3\n");
    assert_eq!(told(&index, &query), Some((1, 0)));
}
