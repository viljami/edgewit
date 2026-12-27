use rstest::rstest;
use serde_json::{Value, json};

use super::{by_query, imported};

#[test]
fn ratings_are_kept_as_text() {
    let judged = json!([{"query": "red shoe", "ratings": [
        {"docId": "1", "rating": 1.0}, {"docId": "3", "rating": "0.5"}, {"docId": "4", "rating": -3}
    ]}]);
    let kept = json!([{"query": "red shoe", "ratings": [
        {"docId": "1", "rating": "1.0"}, {"docId": "3", "rating": "0.5"}, {"docId": "4", "rating": "-3"}
    ]}]);
    assert_eq!(imported(&judged).map(Value::Array), Ok(kept));
}

#[rstest]
#[case::nothing(json!(null), "judgmentRatings must be a list of queries with their ratings.")]
#[case::no_query(json!([{"ratings": []}]), "query of judgmentRatings must not be null")]
#[case::no_ratings(json!([{"query": "q"}]), "queryText q must have a list of rating data.")]
#[case::no_id(
    json!([{"query": "q", "ratings": [{"rating": 1}]}]),
    "docId for queryText q must not be null or empty"
)]
#[case::empty_id(
    json!([{"query": "q", "ratings": [{"docId": "", "rating": 1}]}]),
    "docId for queryText q must not be null or empty"
)]
#[case::no_rating(
    json!([{"query": "q", "ratings": [{"docId": "1"}]}]),
    "rating for queryText q must not be null"
)]
#[case::text(
    json!([{"query": "q", "ratings": [{"docId": "1", "rating": "x"}]}]),
    "rating 'x' for queryText q must be a valid float"
)]
#[case::endless(
    json!([{"query": "q", "ratings": [{"docId": "1", "rating": "1e39"}]}]),
    "rating '1e39' for queryText q must be a valid float"
)]
fn ratings_that_are_refused(#[case] judged: Value, #[case] why: &str) {
    assert_eq!(imported(&judged), Err(why.to_owned()));
}

#[test]
fn a_later_judgment_replaces_an_earlier_one() {
    let one = json!({"judgmentRatings": [
        {"query": "q", "ratings": [{"docId": "1", "rating": "1"}, {"docId": "2", "rating": "0.5"}]},
        {"query": "without ratings"},
        {"ratings": []},
    ]});
    let other = json!({"judgmentRatings": [
        {"query": "q", "ratings": [{"docId": "1", "rating": "0.2"}, {"rating": "3"}, {"docId": "5"}]},
        {"query": "r", "ratings": [{"docId": "1", "rating": "2"}]},
    ]});
    let found = by_query(&[one, json!({}), other]).expect("ratings");
    assert_eq!(found.len(), 2);
    assert_eq!(found["q"], [("1".into(), 0.2), ("2".into(), 0.5)].into());
    assert_eq!(found["r"], [("1".into(), 2.0)].into());
}

#[rstest]
#[case::text("x")]
#[case::endless("Infinity")]
fn a_stored_rating_that_is_no_number(#[case] rating: &str) {
    let judged =
        json!({"judgmentRatings": [{"query": "q", "ratings": [{"docId": "1", "rating": rating}]}]});
    let why = format!(
        "Invalid judgment rating [{rating}] for document [1]: rating must be a finite number"
    );
    assert_eq!(by_query(&[judged]), Err(why));
}

#[test]
fn a_query_with_other_fields_is_found_by_its_text() {
    let judged = json!({"judgmentRatings": [
        {"query": "hat#{\"brand\":\"a\"}", "ratings": [{"docId": "1", "rating": "1.0"}]}
    ]});
    let found = by_query(&[judged]).expect("ratings");
    assert_eq!(found["hat"].get("1"), Some(&1.0));
}
