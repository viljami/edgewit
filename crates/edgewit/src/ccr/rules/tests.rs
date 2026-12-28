use rstest::rstest;

use super::{Rule, load, save};
use crate::ccr::settings::Own;

fn rule(follower_index_pattern: Option<&str>) -> Rule {
    Rule {
        leader_alias: "edge-1".to_owned(),
        name: "logs".to_owned(),
        pattern: "logs-*".to_owned(),
        follower_index_pattern: follower_index_pattern.map(str::to_owned),
        user: None,
        settings: Own::new(),
    }
}

#[rstest]
#[case::same_name(None, "logs-1")]
#[case::renamed(Some("copy-{{leader_index}}"), "copy-logs-1")]
#[case::renamed_twice(Some("{{leader_index}}-{{leader_index}}"), "logs-1-logs-1")]
fn a_follower_is_named_after_its_leader(#[case] pattern: Option<&str>, #[case] follower: &str) {
    assert_eq!(rule(pattern).follower("logs-1"), follower);
}

#[test]
fn rules_round_trip_through_their_file() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    assert_eq!(load(dir.path()).expect("no file yet"), Vec::new());
    let rules = vec![rule(None), rule(Some("copy-{{leader_index}}"))];
    save(dir.path(), &rules).expect("saved");
    assert_eq!(load(dir.path()).expect("loaded"), rules);
}
