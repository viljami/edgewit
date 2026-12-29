use super::*;

#[test]
fn rate_limited_items_go_again_and_other_failures_stop() {
    let batch = || vec!["a".to_owned(), "b".to_owned()];
    assert!(
        rate_limited(r#"{"errors":false,"items":[]}"#, batch())
            .unwrap()
            .is_empty()
    );
    let answer =
        r#"{"errors": true, "items": [{"index": {"status": 201}}, {"index": {"status": 429}}]}"#;
    assert_eq!(rate_limited(answer, batch()).unwrap(), ["b"]);
    let answer =
        r#"{"errors": true, "items": [{"index": {"status": 400}}, {"index": {"status": 429}}]}"#;
    assert!(rate_limited(answer, batch()).is_err());
    assert!(rate_limited(r#"{"errors": true, "items": []}"#, batch()).is_err());
    assert!(rate_limited("nope", batch()).is_err());
}
