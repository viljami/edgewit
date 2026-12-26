use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::of_the_request(
    400,
    "illegal_argument_exception",
    "IllegalArgumentException",
    "Invalid Request"
)]
#[case::a_query(400, "parsing_exception", "ParsingException", "Invalid Request")]
#[case::no_index(
    404,
    "index_not_found_exception",
    "IndexNotFoundException",
    "System Error"
)]
#[case::with_a_status(500, "status_exception", "OpenSearchStatusException", "System Error")]
fn a_failure_names_its_class(
    #[case] status: u16,
    #[case] kind: &str,
    #[case] class: &str,
    #[case] who: &str,
) {
    let fault = Fault {
        status,
        kind: kind.to_owned(),
        reason: "why".to_owned(),
    };
    let body = json!({"status": status, "error": {"type": class, "reason": who, "details": "why"}});
    assert_eq!(fault.body(), body);
}

#[test]
fn a_refusal_is_a_failure() {
    let fault = Fault::from(Refusal::bad("why"));
    assert_eq!((fault.status, fault.reason.as_str()), (400, "why"));
    assert_eq!(fault.kind, "illegal_argument_exception");
}
