use rstest::rstest;

use super::*;

#[rstest]
#[case(400, "illegal_argument")]
#[case(409, "version_conflict_engine")]
#[case(500, "internal_server_error")]
fn a_failure_counts_under_a_name(#[case] status: u16, #[case] name: &str) {
    let reason = "no".to_owned();
    let Wrong(counted, _) = Wrong::from(Failed { status, reason });
    assert_eq!(counted, name);
}
