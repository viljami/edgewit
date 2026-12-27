use rstest::rstest;

use super::*;

#[rstest]
#[case::nothing("", Ok(""))]
#[case::empty("{}", Ok(""))]
#[case::given(r#"{"secure_settings_password": "changeme"}"#, Ok("changeme"))]
#[case::list(
    "[]",
    Err("[1:1] [reload_secure_settings] Expected START_OBJECT but was: START_ARRAY")
)]
#[case::unknown(r#"{"x": 1}"#, Err("[1:2] [reload_secure_settings] unknown field [x]"))]
#[case::number(
    r#"{"secure_settings_password": 1}"#,
    Err(
        "[1:30] [reload_secure_settings] secure_settings_password doesn't support values of type: VALUE_NUMBER"
    )
)]
fn a_body_has_one_password(#[case] body: &str, #[case] expected: Result<&str, &str>) {
    let read = password(body.as_bytes());
    let read = read.as_deref().map_err(|error| error.reason.as_str());
    assert_eq!(read, expected);
}
