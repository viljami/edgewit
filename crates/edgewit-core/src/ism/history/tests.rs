use rstest::rstest;

use super::*;
use crate::ism::managed::Step;

#[rstest]
#[case::none(None, true)]
#[case::done(Some("completed"), true)]
#[case::failed(Some("failed"), true)]
#[case::begins(Some("starting"), false)]
#[case::waits(Some("condition_not_met"), false)]
fn a_step_that_only_waits_is_no_news(#[case] status: Option<&str>, #[case] is_kept: bool) {
    let managed = Managed {
        step: status.map(|status| Step {
            name: "s".to_owned(),
            start_time: 1,
            status: status.to_owned(),
        }),
        ..Managed::default()
    };
    let document = document("logs", &managed, 7);
    assert_eq!(document.is_some(), is_kept);
    if let Some(document) = document {
        let shown = &document["managed_index_meta_data"];
        assert_eq!(
            (&shown["index"], &shown["history_timestamp"]),
            (&json!("logs"), &json!(7))
        );
        let names = shown.as_object().unwrap().keys();
        let of_the_answer = |name: &&String| name.starts_with("index.") || *name == "enabled";
        assert_eq!(names.filter(of_the_answer).count(), 0);
    }
}

#[test]
fn the_settings_say_what_is_kept() {
    let of = |name: &str| {
        let rest = name.strip_prefix("plugins.index_state_management.history.");
        let value = match rest.unwrap() {
            "enabled" => "false",
            "max_docs" => "7",
            "max_age" => "2h",
            "rollover_check_period" => "3m",
            "rollover_retention_period" => "4d",
            "number_of_shards" => "5",
            _ => "6",
        };
        value.to_owned()
    };
    let expected = Rules {
        rolling: Rolling {
            enabled: false,
            most: 7,
            oldest: Duration::from_secs(7200),
            every: Duration::from_secs(180),
            kept: DAY * 4,
        },
        shards: 5,
        replicas: 6,
    };
    assert_eq!(Rules::of(of), expected);
    assert_eq!(Rules::of(|_| String::new()), DEFAULT);
}

#[test]
fn an_index_has_the_day_it_begins_in_its_name() {
    let name = ".opendistro-ism-managed-index-history-2023.11.14-1";
    assert_eq!(index_at(1_700_000_000_000), name);
}

/// The answer to `GET .opendistro-ism-managed-index-history-*/_mapping` of OpenSearch 3.10.1.
#[test]
fn the_mapping_is_that_of_opensearch() {
    let theirs = include_str!("tests/mapping.json");
    let theirs: Value = serde_json::from_str(theirs).unwrap();
    assert_eq!(index(&DEFAULT)["mappings"], theirs);
}
