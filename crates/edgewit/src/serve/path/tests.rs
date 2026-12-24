use rstest::rstest;

use super::trimmed;

#[rstest]
#[case::root("/", None)]
#[case::no_slash("/logs/_search?q=a/", None)]
#[case::one("/logs/", Some("/logs"))]
#[case::with_a_query("/logs/_search/?q=a/&size=1", Some("/logs/_search?q=a/&size=1"))]
#[case::two("/_cat//", Some("/_cat"))]
#[case::only_slashes("//?pretty", Some("/?pretty"))]
#[case::in_the_middle("/_cat//indices", None)]
#[case::encoded("/logs%2F", None)]
#[case::whole("http://localhost:9200/logs/?v", Some("http://localhost:9200/logs?v"))]
fn the_slashes_at_the_end_are_left_out(#[case] uri: &str, #[case] expected: Option<&str>) {
    let trimmed = trimmed(&uri.parse().unwrap());
    assert_eq!(trimmed.map(|uri| uri.to_string()).as_deref(), expected);
}
