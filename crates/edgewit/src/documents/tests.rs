use rstest::rstest;

use super::*;

fn query(refresh: &str) -> Vec<(String, String)> {
    vec![("refresh".to_owned(), refresh.to_owned())]
}

#[rstest]
#[case("", Refresh::Yes)]
#[case("true", Refresh::Yes)]
#[case("wait_for", Refresh::WaitFor)]
#[case("false", Refresh::No)]
fn refresh_values(#[case] value: &str, #[case] expected: Refresh) {
    assert_eq!(Refresh::parse(&query(value)).unwrap(), expected);
}

#[test]
fn refresh_defaults_to_no_and_refuses_other_values() {
    assert_eq!(Refresh::parse(&[]).unwrap(), Refresh::No);
    assert_eq!(
        Refresh::parse(&query("bogus")).unwrap_err().status(),
        StatusCode::BAD_REQUEST
    );
}

#[test]
fn location_segments_are_form_encoded_like_opensearch() {
    assert_eq!(encode("a/b c_é"), "a%2Fb+c_%C3%A9");
    assert_eq!(encode("plain-id.1*"), "plain-id.1*");
    assert_eq!(encode("~"), "%7E");
}
