use rstest::rstest;

use super::name_of;

#[rstest]
#[case(400, "BAD_REQUEST")]
#[case(404, "NOT_FOUND")]
#[case(500, "INTERNAL_SERVER_ERROR")]
#[case(0, "INTERNAL_SERVER_ERROR")]
fn a_status_has_the_name_of_opensearch(#[case] status: u16, #[case] name: &str) {
    assert_eq!(name_of(status), name);
}
