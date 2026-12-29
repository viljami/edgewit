use rstest::rstest;

use super::*;

#[rstest]
#[case::one("plugins.rollup.enabled", Some("opendistro.rollup.enabled"))]
#[case::the_old_one_itself("opendistro.rollup.enabled", None)]
#[case::one_that_is_new("plugins.alerting.monitor.max_triggers", None)]
#[case::one_of_the_server("cluster.max_shards_per_node", None)]
fn a_setting_may_have_an_old_name(#[case] name: &str, #[case] old: Option<&str>) {
    assert_eq!(of(name), old);
}

#[test]
fn each_old_name_is_that_of_a_setting_with_the_same_values() {
    let shown = |(name, kind, default): &(&str, Kind, &str)| {
        let today = name.replace(BEFORE, TODAY);
        format!("{today} {kind:?} {default}")
    };
    let of_today = super::super::all().filter(|(name, ..)| !name.starts_with(BEFORE));
    let today: Vec<String> = of_today.map(shown).collect();
    // OpenSearch lets only the name of today be negative.
    let differs = "plugins.alerting.alert_history_max_docs AtLeast(0) 1000";
    for old in KNOWN.iter().map(shown).filter(|old| old != differs) {
        assert!(today.contains(&old), "{old}");
    }
}
