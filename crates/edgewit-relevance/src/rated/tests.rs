use std::collections::BTreeMap;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{Correction, failed, query, retried, sum_up};
use crate::prompt::Scale;

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

/// Two queries, one with a document that the model did not rate.
#[fixture]
fn queries() -> Vec<Value> {
    let rated = BTreeMap::from([("1".to_owned(), 1.0), ("9".to_owned(), 0.5)]);
    vec![
        query("hat", &ids(&["1"]), &rated, None),
        query("shoe", &ids(&["1", "2"]), &rated, Some("too slow".into())),
    ]
}

#[rstest]
fn a_query_says_what_has_no_rating(queries: Vec<Value>) {
    assert_eq!(
        queries,
        [
            json!({"query": "hat", "ratings": [{"docId": "1", "rating": "1.0"}]}),
            json!({
                "query": "shoe", "ratings": [{"docId": "1", "rating": "1.0"}], "failures": [{"docId": "2"}],
                "failureReason": "too slow",
            }),
        ]
    );
    assert_eq!(failed(&queries), [("shoe", ids(&["2"]))]);
}

#[rstest]
fn a_judgment_counts_its_queries(mut queries: Vec<Value>) {
    let mut metadata = json!({"size": 5});
    sum_up(&mut metadata, &queries);
    let expected = json!({
        "size": 5, "totalQueries": 2, "successfulQueries": 1, "failedQueries": 1, "lastFailureReason": "too slow",
    });
    assert_eq!(metadata, expected);
    let rated = BTreeMap::from([("2".to_owned(), 0.25)]);
    retried(
        &mut queries,
        vec![query("shoe", &ids(&["2"]), &rated, None)],
    );
    sum_up(&mut metadata, &queries);
    let expected =
        json!({"size": 5, "totalQueries": 2, "successfulQueries": 2, "failedQueries": 0});
    assert_eq!(metadata, expected);
    let ratings = json!([{"docId": "1", "rating": "1.0"}, {"docId": "2", "rating": "0.25"}]);
    assert_eq!(queries[1], json!({"query": "shoe", "ratings": ratings}));
}

#[rstest]
fn a_second_failure_replaces_the_first(mut queries: Vec<Value>) {
    let again = query(
        "shoe",
        &ids(&["2"]),
        &BTreeMap::new(),
        Some("still slow".into()),
    );
    retried(
        &mut queries,
        vec![again, query("nope", &[], &BTreeMap::new(), None)],
    );
    assert_eq!(queries.len(), 2);
    assert_eq!(queries[1]["failureReason"], "still slow");
    assert_eq!(queries[1]["failures"], json!([{"docId": "2"}]));
    assert_eq!(
        queries[1]["ratings"],
        json!([{"docId": "1", "rating": "1.0"}])
    );
}

fn correction(query: &str, id: &str, rating: &Value) -> Result<Vec<Correction>, String> {
    Correction::all(&json!([{"query": query, "ratings": [{"docId": id, "rating": rating}]}]))
}

fn corrected(queries: &mut [Value], query: &str, id: &str) -> Result<(), (u16, String)> {
    let one = correction(query, id, &json!(0.75))
        .expect("a correction")
        .remove(0);
    one.apply(queries)
}

#[rstest]
fn ratings_are_corrected(mut queries: Vec<Value>) {
    assert_eq!(corrected(&mut queries, "shoe", "1"), Ok(()));
    assert_eq!(corrected(&mut queries, "shoe", "2"), Ok(()));
    let ratings = json!([{"docId": "1", "rating": "0.75"}, {"docId": "2", "rating": "0.75"}]);
    assert_eq!(queries[1]["ratings"], ratings);
    assert_eq!(queries[1].get("failures"), None);
    assert_eq!(queries[0]["ratings"][0]["rating"], "1.0");
}

#[rstest]
#[case::query("nope", "1", 404, "Query not found in judgment: nope")]
#[case::document(
    "hat",
    "2",
    400,
    "Document 2 is not part of query [hat] in this judgment"
)]
fn a_correction_of_something_else(
    mut queries: Vec<Value>,
    #[case] query: &str,
    #[case] id: &str,
    #[case] status: u16,
    #[case] why: &str,
) {
    assert_eq!(
        corrected(&mut queries, query, id),
        Err((status, why.to_owned()))
    );
}

#[rstest]
#[case::nothing(json!(null), "judgmentRatings is required")]
#[case::no_list(json!({}), "expected a list of {query, ratings:[{docId, rating}]} objects")]
#[case::no_object(json!([1]), "expected a list of {query, ratings:[{docId, rating}]} objects")]
#[case::ratings_as_text(json!([{"query": "a", "ratings": "x"}]), "expected a list of {query, ratings:[{docId, rating}]} objects")]
#[case::no_ratings(json!([{"query": "a"}]), "each entry must have a ratings list")]
#[case::empty(json!([{"query": "a", "ratings": []}]), "at least one rating is required")]
#[case::no_query(json!([{"ratings": [{"docId": "1", "rating": 1}]}]), "each rating must have a query, docId and rating")]
#[case::no_id(json!([{"query": "a", "ratings": [{"rating": 1}]}]), "each rating must have a query, docId and rating")]
#[case::blank(json!([{"query": "a", "ratings": [{"docId": "1", "rating": " "}]}]), "each rating must have a query, docId and rating")]
fn corrections_that_cannot_be_read(#[case] given: Value, #[case] why: &str) {
    assert_eq!(Correction::all(&given), Err(why.to_owned()));
}

#[rstest]
#[case::least(Scale::Score, json!(0), None)]
#[case::most(Scale::Score, json!("1"), None)]
#[case::above(Scale::Score, json!(1.1), Some("rating '1.1' for docId 7 must be a number between 0 and 1"))]
#[case::not_a_number(Scale::Score, json!("NaN"), Some("rating 'NaN' for docId 7 must be a number between 0 and 1"))]
#[case::word(Scale::Score, json!("x"), Some("rating 'x' for docId 7 must be a number between 0 and 1"))]
#[case::yes(Scale::Binary, json!(1.0), None)]
#[case::no(Scale::Binary, json!("0"), None)]
#[case::half(Scale::Binary, json!(0.5), Some("rating '0.5' for docId 7 must be 0 or 1 for a RELEVANT_IRRELEVANT judgment"))]
fn a_rating_has_to_fit(#[case] scale: Scale, #[case] rating: Value, #[case] why: Option<&str>) {
    let one = correction("a", "7", &rating)
        .expect("a correction")
        .remove(0);
    let checked = Correction::valid(std::slice::from_ref(&one)).and_then(|()| one.check(scale));
    assert_eq!(checked.err().as_deref(), why);
}

#[test]
fn a_thousand_ratings_are_corrected_at_once() {
    let one = correction("a", "7", &json!(1))
        .expect("a correction")
        .remove(0);
    let mut all = vec![one.clone(); 1000];
    assert_eq!(Correction::valid(&all), Ok(()));
    all.push(one);
    let why = "at most 1000 rating adjustments are allowed per request, got 1001";
    assert_eq!(Correction::valid(&all), Err(why.to_owned()));
}
