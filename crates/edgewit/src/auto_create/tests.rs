use rstest::rstest;

use super::*;

fn refuses(why: &str) -> Verdict {
    Verdict::Refused(why.to_owned())
}

#[rstest]
#[case::not_set(None, Verdict::Allowed)]
#[case::on(Some("true"), Verdict::Allowed)]
#[case::empty(Some(""), Verdict::Allowed)]
#[case::off(Some("false"), Verdict::Off)]
#[case::named(Some("logs-1"), Verdict::Allowed)]
#[case::spaces(Some(" other , +logs-* "), Verdict::Allowed)]
#[case::first_match(
    Some("-logs-*,+logs-1"),
    refuses("contains [-logs-*] which forbids automatic creation of the index")
)]
#[case::no_match(Some("metrics-*"), refuses("([metrics-*]) doesn't match"))]
fn the_first_matching_pattern_decides(#[case] setting: Option<&str>, #[case] expected: Verdict) {
    assert_eq!(verdict(setting, "logs-1"), expected);
}

/// Two writes may both see that a name is missing; the one that then finds it there goes on.
#[rstest]
#[case::made(Ok(1), Ok(Some(1)))]
#[case::by_another(Err(IndexError::already_exists("logs-1")), Ok(None))]
#[case::wrong(
    Err(IndexError::not_found("logs-1")),
    Err(ErrorKind::IndexNotFoundException)
)]
fn what_another_write_made_is_no_error(
    #[case] made: Result<u8, IndexError>,
    #[case] expected: Result<Option<u8>, ErrorKind>,
) {
    assert_eq!(unless_there(made).map_err(|error| error.kind), expected);
}
