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
