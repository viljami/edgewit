//! Date math in index names.

use rstest::rstest;

use super::resolve;

/// 2026-12-19T10:30:00Z.
const NOW: i64 = 1_797_676_200_000;

#[rstest]
#[case("logs", "logs")]
#[case("<logs-{2026-12-19||/M{yyyy-MM-dd|UTC}}>", "logs-2026-12-01")]
#[case("<{2026-12-19||/w{yyyy-MM-dd|Europe/Helsinki}}>", "2026-12-14")]
#[case("<{2026.12.19||/d{yyyy.MM.dd|UTC}}>", "2026.12.19")]
#[case("<{2026||/y{yyyy|+02:00}}>", "2026")]
#[case("<logs-{now/d}>", "logs-2026.12.19")]
#[case("<logs-{now/M{yyyy.MM}}-x>", "logs-2026.12-x")]
#[case("<a\\{b\\}-{now/d{yyyy}}>", "a{b}-2026")]
fn date_math_names_resolve(#[case] name: &str, #[case] resolved: &str) {
    assert_eq!(
        resolve(name, NOW).map_err(|error| error.reason),
        Ok(resolved.to_owned())
    );
}

#[rstest]
#[case("<{nope||/d{yyyy-MM-dd|UTC}}>")]
#[case("<{2026-12-19||/x{yyyy-MM-dd|UTC}}>")]
#[case("<{now/d{yyyy|Nope/Zone}}>")]
#[case("<{now/d>")]
fn names_that_do_not_resolve_are_refused(#[case] name: &str) {
    let refused = resolve(name, NOW).unwrap_err();
    let expression = &name[1..name.len() - 1];
    assert_eq!(
        refused.reason,
        format!("invalid dynamic name expression [{expression}]")
    );
}
