use super::*;

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn flags_set_targets_and_limits() {
    let options = options(&args(
        "--data d.json --docs 1000 --clients 2 --edgewit http://e:1 --edgewit-container ew --opensearch-container os",
    ))
    .unwrap();
    assert_eq!(options.data, "d.json");
    assert_eq!(options.docs, Some(1000));
    assert_eq!(options.clients, 2);
    assert_eq!(options.targets[0].url, "http://e:1");
    assert_eq!(options.targets[0].container.as_deref(), Some("ew"));
    assert_eq!(options.targets[1].container.as_deref(), Some("os"));
}

#[test]
fn a_server_can_be_left_out() {
    let options = options(&args("--data d.json --opensearch none --quickwit none")).unwrap();
    assert_eq!(options.targets.len(), 1);
    assert_eq!(options.targets[0].name, "edgewit");
}

#[test]
fn bad_flags_are_refused() {
    assert!(options(&args("--docs 5")).is_err());
    assert!(options(&args("--data d --nope 1")).is_err());
    assert!(options(&args("--data d --bulk 0")).is_err());
    assert!(options(&args("--data")).is_err());
}

#[test]
fn summaries_show_totals_or_errors() {
    assert_eq!(
        summary(r#"{"hits":{"total":{"value":10000,"relation":"gte"}}}"#),
        "10000 gte"
    );
    assert_eq!(
        summary(r#"{"error":{"type":"parsing_exception"}}"#),
        "error parsing_exception"
    );
    assert_eq!(summary("nope"), "not JSON");
}

#[test]
fn load_flags_set_client_counts_and_duration() {
    let parsed = options(&args("--skip-ingest true --load 1,4,16 --load-seconds 5")).unwrap();
    assert_eq!(parsed.load, [1, 4, 16]);
    assert_eq!(parsed.load_time, Duration::from_secs(5));
    assert!(options(&args("--skip-ingest true --load 0,4")).is_err());
}

#[test]
fn quickwit_is_a_third_target() {
    let parsed = options(&args(
        "--data d.json --quickwit http://q:7280 --quickwit-container qw",
    ))
    .unwrap();
    assert_eq!(parsed.targets.len(), 3);
    assert_eq!(parsed.targets[2].url, "http://q:7280");
    assert_eq!(parsed.targets[2].container.as_deref(), Some("qw"));
    let parsed = options(&args("--data d.json --quickwit none")).unwrap();
    assert_eq!(parsed.targets.len(), 2);
}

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
