use axum::{
    body::to_bytes,
    http::{StatusCode, header::CONTENT_TYPE},
    response::Response,
};
use rstest::rstest;
use serde_json::{Value, json as value};

use super::{is_pretty, json};

fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

async fn body_text(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[rstest]
#[case::absent(&[], false)]
#[case::other_param_only(&[("format", "json")], false)]
#[case::empty(&[("pretty", "")], true)]
#[case::true_(&[("pretty", "true")], true)]
#[case::false_(&[("pretty", "false")], false)]
#[case::last_false_wins(&[("pretty", "true"), ("pretty", "false")], false)]
#[case::last_true_wins(&[("pretty", "false"), ("pretty", "true")], true)]
#[case::last_wins_over_bad_value(&[("pretty", "yes"), ("pretty", "true")], true)]
fn is_pretty_reads_boolean(#[case] pairs: &[(&str, &str)], #[case] expected: bool) {
    assert_eq!(is_pretty(&params(pairs)).ok(), Some(expected));
}

#[rstest]
#[case::yes("yes")]
#[case::upper_true("TRUE")]
#[case::upper_false("False")]
#[case::one("1")]
#[case::zero("0")]
#[tokio::test]
async fn is_pretty_rejects_non_boolean_with_opensearch_error(#[case] value: &str) {
    let response = is_pretty(&params(&[("pretty", value)])).unwrap_err();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body: Value = serde_json::from_str(&body_text(response).await).unwrap();
    let reason = format!("Failed to parse value [{value}] as only [true] or [false] are allowed.");
    assert_eq!(
        body,
        value!({
            "error": {
                "root_cause": [{ "type": "illegal_argument_exception", "reason": reason }],
                "type": "illegal_argument_exception",
                "reason": reason,
            },
            "status": 400,
        })
    );
}

#[rstest]
#[case::compact(false, "{\"a\":1}")]
#[case::pretty(true, "{\n  \"a\": 1\n}\n")]
#[tokio::test]
async fn json_renders_200_application_json(#[case] pretty: bool, #[case] expected: &str) {
    let response = json(&value!({ "a": 1 }), pretty);

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[CONTENT_TYPE],
        "application/json; charset=UTF-8"
    );
    assert_eq!(body_text(response).await, expected);
}
