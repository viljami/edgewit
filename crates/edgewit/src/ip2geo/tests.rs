use rstest::rstest;
use serde_json::{Value, json};

use super::{Given, too_seldom, uses, valid, written, wrong_days};

fn given(endpoint: Option<&str>, days: Option<i64>) -> Given {
    Given {
        endpoint: endpoint.map(str::to_owned),
        days,
    }
}

#[rstest]
#[case::nothing("", given(None, None))]
#[case::empty("{}", given(None, None))]
#[case::both(
    r#"{"endpoint":"e","update_interval_in_days":2}"#,
    given(Some("e"), Some(2))
)]
#[case::days_as_text(r#"{"update_interval_in_days":"2"}"#, given(None, Some(2)))]
fn a_body_is_read(#[case] body: &str, #[case] read: Given) {
    assert_eq!(Given::read("p", body.as_bytes()).unwrap(), read);
}

#[rstest]
#[case::unknown(r#"{"x":5}"#, "[1:2] [p] unknown field [x]")]
#[case::list("[]", "[1:1] [p] Expected START_OBJECT but was: START_ARRAY")]
#[case::number_as_endpoint(
    r#"{"endpoint":5}"#,
    "[1:13] [p] endpoint doesn't support values of type: VALUE_NUMBER"
)]
#[case::list_of_days(
    r#"{"update_interval_in_days":[]}"#,
    "[1:28] [p] update_interval_in_days doesn't support values of type: START_ARRAY"
)]
#[case::word(
    r#"{"update_interval_in_days":"x"}"#,
    "[1:28] [p] failed to parse field [update_interval_in_days]"
)]
fn a_wrong_body_is_refused(#[case] body: &str, #[case] why: &str) {
    assert_eq!(Given::read("p", body.as_bytes()).unwrap_err().reason, why);
}

#[test]
fn all_that_is_wrong_is_told_together() {
    assert_eq!(valid(&[]), Ok(()));
    let refused = valid(&["a".to_owned(), "b".to_owned()]).unwrap_err();
    assert_eq!(refused.reason, "Validation Failed: 1: a;2: b;");
}

#[test]
fn a_database_is_read_again_before_it_is_too_old() {
    assert_eq!(wrong_days(None), None);
    assert_eq!(wrong_days(Some(1)), None);
    assert!(wrong_days(Some(0)).is_some());
    assert_eq!(too_seldom(3, None), None);
    assert_eq!(too_seldom(3, Some(4)), None);
    let why = "updateInterval 3 should be smaller than 3";
    assert_eq!(too_seldom(3, Some(3)).as_deref(), Some(why));
}

#[rstest]
#[case::its(json!({"processors": [{"ip2geo": {"field": "ip", "datasource": "d"}}]}), true)]
#[case::another(json!({"processors": [{"ip2geo": {"field": "ip", "datasource": "e"}}]}), false)]
#[case::other_kind(json!({"processors": [{"set": {"field": "datasource", "datasource": "d"}}]}), false)]
#[case::inside(
    json!({"processors": [{"foreach": {"field": "ips", "processor": {"ip2geo": {"datasource": "d"}}}}]}),
    true
)]
#[case::after_a_failure(json!({"on_failure": [{"ip2geo": {"datasource": "d"}}]}), true)]
fn a_datasource_is_in_use(#[case] pipeline: Value, #[case] is_used: bool) {
    assert_eq!(uses(&pipeline, "d"), is_used);
}

#[test]
fn a_time_is_written_as_a_date() {
    assert_eq!(written(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
}
