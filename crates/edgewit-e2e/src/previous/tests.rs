use rstest::rstest;

use super::{CHANGELOG, is_newer, releases_before};

const LISTED: &str = "# Changelog\n\n## [Unreleased]\n\n## [30.1.0](https://example.com) - 2026-12-29\n\n### Fixed\n\n\
                      ## [30.0.1](https://example.com) - 2026-12-28\n## [30.0.0] - 2026-12-28\n## [9.12.3] - 2026-12-20\n";

#[rstest]
#[case::next_minor("30.1.0", "30.0.1", true)]
#[case::as_numbers("30.0.0", "9.12.3", true)]
#[case::the_same("30.0.1", "30.0.1", false)]
#[case::older("30.0.0", "30.0.1", false)]
#[case::with_a_line_end("30.1.0\n", "30.0.1", true)]
#[case::no_version("unknown", "30.0.1", false)]
#[case::four_parts("31.0.0.1", "30.0.1", false)]
fn a_newer_version_is_told(#[case] version: &str, #[case] than: &str, #[case] newer: bool) {
    assert_eq!(is_newer(version, than), newer);
}

#[test]
fn releases_before_one_are_listed_newest_first() {
    let before: Vec<&str> = releases_before(LISTED, "30.0.1").collect();
    assert_eq!(before, ["30.0.0", "9.12.3"]);
}

#[test]
fn the_changelog_lists_releases_before_this_one() {
    assert!(
        releases_before(CHANGELOG, env!("CARGO_PKG_VERSION"))
            .next()
            .is_some()
    );
}
