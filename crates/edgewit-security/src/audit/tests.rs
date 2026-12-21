use rstest::rstest;

use super::Category;

#[rstest]
#[case::upper("FAILED_LOGIN", Category::FailedLogin)]
#[case::lower("granted_privileges", Category::GrantedPrivileges)]
#[case::legacy_index_attempt(
    "OPENDISTRO_SECURITY_INDEX_ATTEMPT",
    Category::OpendistroSecurityIndexAttempt
)]
#[case::api_tokens("API_TOKEN_WRITE", Category::ApiTokenWrite)]
fn categories_parse_in_any_case(#[case] text: &str, #[case] expected: Category) {
    assert_eq!(text.parse::<Category>(), Ok(expected));
    assert_eq!(expected.name(), text.to_ascii_uppercase());
}

#[test]
fn unknown_category_is_refused() {
    let err = "LOGIN".parse::<Category>().unwrap_err();
    assert_eq!(err.to_string(), "unknown audit category [LOGIN]");
}

#[test]
fn categories_serialize_as_their_names() {
    let json = serde_json::to_string(&[Category::IndexEvent, Category::Authenticated]).unwrap();
    assert_eq!(json, r#"["INDEX_EVENT","AUTHENTICATED"]"#);
}
