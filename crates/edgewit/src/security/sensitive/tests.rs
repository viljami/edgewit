use rstest::rstest;

use super::*;

#[rstest]
#[case::by_name(r#"{"persistent":{"plugins.security.dls.write_blocked":true}}"#, true)]
#[case::nested(
    r#"{"transient":{"plugins":{"security":{"dfm_empty_overrides_all":null}}}}"#,
    true
)]
#[case::by_a_pattern(r#"{"persistent":{"plugins.security.d*":null}}"#, true)]
#[case::by_all(r#"{"persistent":{"*":null}}"#, true)]
#[case::another_pattern(r#"{"persistent":{"plugins.query.*":null}}"#, false)]
#[case::another(r#"{"persistent":{"search.max_buckets":1}}"#, false)]
#[case::no_section(r#"{"plugins.security.dls.write_blocked":true}"#, false)]
#[case::not_json("{", false)]
#[case::nothing("", false)]
fn a_body_that_changes_one(#[case] body: &str, #[case] expected: bool) {
    assert_eq!(changes(body.as_bytes()), expected);
}
