use rstest::rstest;
use serde_json::json;

use super::{Explain, product};
use crate::search::{query::Query, request::SearchRequest};

fn query(boost: f32) -> SearchRequest {
    SearchRequest {
        query: Query::MatchAll { boost },
        ..SearchRequest::default()
    }
}

/// `top_hits` and `collapse` search again with queries of their own, whose hits explain the score of the request's.
#[rstest]
#[case::nothing(Explain::No, Explain::No)]
#[case::the_query_it_came_from(Explain::Own, Explain::Of(Box::new(query(2.0).query)))]
#[case::the_first_of_all(
    Explain::Of(Box::new(query(1.0).query)),
    Explain::Of(Box::new(query(1.0).query)),
)]
fn a_part_explains_the_whole(#[case] explain: Explain, #[case] expected: Explain) {
    assert_eq!(explain.part_of(&query(2.0)), expected);
}

#[test]
fn a_weight_is_a_step_of_its_own() {
    let score = json!({"value": 1.5, "description": "a score", "details": []});

    let (value, shown) = product(&score, 2.0, "primaryWeight");

    assert!((value - 3.0).abs() < f32::EPSILON);
    let weight = json!({"value": 2.0, "description": "primaryWeight", "details": []});
    assert_eq!(
        shown,
        json!({"value": 3.0, "description": "product of:", "details": [score, weight]})
    );
}
