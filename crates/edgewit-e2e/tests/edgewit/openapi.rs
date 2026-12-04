//! `GET /_edgewit/openapi.json` and `GET /_edgewit/docs` served by the release image (T-007).

use edgewit_e2e::base_url;
use rstest::rstest;

#[rstest]
#[case::openapi("/_edgewit/openapi.json", "application/json")]
#[case::docs("/_edgewit/docs", "text/html")]
#[tokio::test]
async fn t001_ac27_edgewit_endpoints_served_by_image(
    #[case] path: &str,
    #[case] content_type: &str,
) {
    let response = reqwest::get(format!("{}{path}", base_url())).await.unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK, "GET {path}");
    let actual = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .map(|value| value.to_str().unwrap().to_owned())
        .unwrap_or_default();
    assert!(
        actual.starts_with(content_type),
        "GET {path}: Content-Type was {actual:?}"
    );
}
