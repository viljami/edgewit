use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::read_items;
use crate::metrics::Refusal;
use edgewit_metrics::Tally;

/// What a `_bulk` that answers each document with one of `statuses` leaves in a tally.
fn read(statuses: &[u16]) -> Result<Tally, Refusal> {
    let item = |status: &u16| json!({"create": {"status": status, "error": {"reason": status.to_string()}}});
    let items: Value = statuses.iter().map(item).collect();
    let mut tally = Tally::default();
    read_items(json!({ "items": items }).to_string().as_bytes(), &mut tally)?;
    Ok(tally)
}

#[test]
fn documents_that_are_refused_are_counted_with_the_first_reason() {
    let tally = read(&[201, 400, 409, 403, 200]).unwrap();
    assert_eq!((tally.rejected, tally.why.as_str()), (2, "400"));
}

/// The client is to send all of it again, which stores nothing twice.
#[rstest]
#[case::busy(429, StatusCode::TOO_MANY_REQUESTS)]
#[case::unavailable(503, StatusCode::SERVICE_UNAVAILABLE)]
#[case::broken(500, StatusCode::SERVICE_UNAVAILABLE)]
fn a_failure_that_passes_fails_the_request(#[case] item: u16, #[case] status: StatusCode) {
    let refused = read(&[201, 400, item]).unwrap_err();
    assert_eq!(refused, Refusal::new(status, item.to_string()));
}

#[test]
fn an_answer_that_is_no_bulk_is_an_error() {
    let refused = read_items(b"{}", &mut Tally::default()).unwrap_err();
    assert_eq!(refused.status, StatusCode::INTERNAL_SERVER_ERROR);
}
