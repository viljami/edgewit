use axum::{
    body::Body,
    http::{HeaderValue, header::CONTENT_TYPE},
};
use rstest::rstest;

use super::{HeaderMap, Paths, Response, StatusCode, answered, named};

#[rstest]
#[case::all(&[], &[], true)]
#[case::wanted(&["/a/_search*"], &[], true)]
#[case::one_of_several(&["/b", "*search?*"], &[], true)]
#[case::another(&["/b"], &[], false)]
#[case::unwanted(&[], &["/b", "/a/*"], false)]
#[case::wanted_and_unwanted(&["*"], &["*q=x"], false)]
#[case::another_unwanted(&["*"], &["/b"], true)]
fn a_request_is_logged_by_its_path(
    #[case] include: &[&str],
    #[case] exclude: &[&str],
    #[case] expected: bool,
) {
    let owned = |list: &[&str]| list.iter().map(|one| (*one).to_owned()).collect();
    let paths = Paths {
        include: owned(include),
        exclude: owned(exclude),
    };
    assert_eq!(paths.has("/a/_search?q=x"), expected);
}

#[rstest]
#[case::none(None, None, "null")]
#[case::own(Some("me"), None, "me")]
#[case::given(None, Some("7"), "null][7")]
#[case::both(Some("me"), Some("7"), "me][7")]
fn a_line_names_the_request(
    #[case] opaque: Option<&'static str>,
    #[case] request: Option<&'static str>,
    #[case] expected: &str,
) {
    let mut headers = HeaderMap::new();
    for (header, name) in [("x-opaque-id", opaque), ("x-request-id", request)] {
        if let Some(name) = name {
            headers.insert(header, HeaderValue::from_static(name));
        }
    }
    assert_eq!(named(&headers), expected);
}

#[test]
fn a_line_says_what_the_answer_is() {
    let mut response = Response::new(Body::from("abc"));
    assert_eq!(answered(&response), "[OK][200][null][3]");
    *response.status_mut() = StatusCode::NON_AUTHORITATIVE_INFORMATION;
    let kind = HeaderValue::from_static("text/plain");
    response.headers_mut().insert(CONTENT_TYPE, kind);
    let expected = "[NON_AUTHORITATIVE_INFORMATION][203][text/plain][3]";
    assert_eq!(answered(&response), expected);
}
