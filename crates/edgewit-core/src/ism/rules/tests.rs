use rstest::rstest;

use super::*;

fn listed(list: &str) -> Vec<String> {
    serde_json::from_str(list).unwrap()
}

#[test]
fn by_default_everything_is_allowed() {
    let rules = Rules::default();
    assert!(
        listed(DEFAULT_ACTIONS)
            .iter()
            .all(|name| rules.allows(name))
    );
    assert!(!rules.denies("backups"));
}

#[rstest]
#[case::security(".opendistro_security", true)]
#[case::dashboards(".kibana_1", true)]
#[case::dashboards_alone(".kibana", true)]
#[case::policies(".opendistro-ism-config", true)]
#[case::history(".opendistro-ism-config-1", false)]
#[case::another_dot("xkibana", false)]
#[case::logs("logs-1", false)]
fn the_default_pattern_is_that_of_the_setting(#[case] name: &str, #[case] expected: bool) {
    assert_eq!(Rules::default().restricts(name), expected);
    let written = Rules {
        restricted: Some(JavaRegex::whole(DEFAULT_RESTRICTED).unwrap()),
        ..Rules::default()
    };
    assert_eq!(written.restricts(name), expected);
}

#[test]
fn a_list_allows_what_it_names() {
    let rules = Rules {
        actions: Some(listed(r#"["delete", "open"]"#)),
        ..Rules::default()
    };
    let allowed = ["open", "delete", "close"].map(|name| rules.allows(name));
    assert_eq!(allowed, [true, true, false]);
}

#[test]
fn repositories_are_denied_by_name_or_pattern() {
    let rules = Rules {
        repositories: listed(r#"["old", "cloud-*"]"#),
        ..Rules::default()
    };
    let denied = ["old", "older", "cloud-1", "disk"].map(|name| rules.denies(name));
    assert_eq!(denied, [true, false, true, false]);
}

#[test]
fn a_pattern_has_to_fit_the_whole_name() {
    let rules = Rules {
        restricted: Some(JavaRegex::whole("logs-[0-9]+").unwrap()),
        ..Rules::default()
    };
    let restricted = ["logs-1", "logs-1a", ".kibana_1"].map(|name| rules.restricts(name));
    assert_eq!(restricted, [true, false, false]);
}
