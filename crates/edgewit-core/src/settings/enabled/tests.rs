use rstest::rstest;
use serde_json::{Value, json};

use crate::settings::{IndexSettings, enabled::Enabled};

fn enabled(settings: &Value) -> Enabled {
    IndexSettings::parse(settings).unwrap().enabled
}

#[rstest]
#[case::none(&json!({}), None, None)]
#[case::reset(&json!({"index.routing.allocation.enable": null}), None, None)]
#[case::flat(&json!({"index.routing.allocation.enable": "new_primaries"}), Some("new_primaries"), None)]
#[case::in_any_case(&json!({"index.routing.allocation.enable": "None"}), Some("None"), None)]
#[case::nested(
    &json!({"index": {"routing": {"allocation": {"enable": "primaries"}, "rebalance": {"enable": "replicas"}}}}),
    Some("primaries"),
    Some("replicas")
)]
fn both_are_kept_as_given(
    #[case] settings: &Value,
    #[case] allocation: Option<&str>,
    #[case] rebalance: Option<&str>,
) {
    let read = enabled(settings);
    assert_eq!(
        (read.allocation.as_deref(), read.rebalance.as_deref()),
        (allocation, rebalance)
    );
}

#[rstest]
#[case::replicas_may_only_move("allocation", "replicas", "REPLICAS")]
#[case::new_primaries_cannot_move("rebalance", "new_primaries", "NEW_PRIMARIES")]
#[case::unknown("allocation", "some", "SOME")]
fn other_values_are_refused(#[case] kind: &str, #[case] value: &str, #[case] shown: &str) {
    let settings = json!({format!("index.routing.{kind}.enable"): value});
    let refusal = IndexSettings::parse(&settings).unwrap_err().reason;
    assert_eq!(refusal, format!("Illegal {kind}.enable value [{shown}]"));
}

#[test]
fn only_what_was_given_is_shown_and_stored() {
    let read = enabled(&json!({"index.routing.rebalance.enable": "none"}));
    let mut shown = json!({});
    read.render(&mut shown);
    assert_eq!(shown, json!({"routing": {"rebalance": {"enable": "none"}}}));
    let stored = serde_json::to_value(IndexSettings::parse(&json!({})).unwrap()).unwrap();
    assert!(stored.get("enabled").is_none(), "{stored}");
}
