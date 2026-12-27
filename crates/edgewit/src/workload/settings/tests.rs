use rstest::rstest;
use serde_json::{Map, json};

use super::*;

fn reason(checked: Result<(), OpenSearchError>) -> Option<String> {
    checked.err().map(|refused| refused.reason().to_owned())
}

#[rstest]
#[case("enabled", Mode::Enabled)]
#[case("monitor_only", Mode::MonitorOnly)]
#[case("disabled", Mode::Disabled)]
fn a_mode_has_a_name(#[case] name: &str, #[case] mode: Mode) {
    assert_eq!(reason(check_mode(name)), None);
    let settings = Store::default();
    assert_eq!(Mode::of(&settings), Mode::MonitorOnly);
    settings.set_transient(&Map::from_iter([(MODE.to_owned(), name.into())]));
    assert_eq!(Mode::of(&settings), mode);
}

#[test]
fn another_mode_is_refused() {
    let refused = reason(check_mode("Enabled"));
    assert_eq!(refused.as_deref(), Some("Enabled is an invalid WlmMode"));
}

/// OpenSearch 3.10.1's words.
#[rstest]
#[case::none(0.0, None)]
#[case::most(0.9, None)]
#[case::negative(-0.1, Some("n value cannot be negative"))]
#[case::more(
    0.91,
    Some("n value cannot be greater than 0.9 as it can result in a node drop")
)]
fn a_threshold_leaves_some_of_the_node(#[case] number: f64, #[case] refusal: Option<&str>) {
    assert_eq!(
        reason(check_threshold("n", number, 0.9)).as_deref(),
        refusal
    );
}

#[rstest]
#[case::equal("0.8", "0.8", None)]
#[case::cpu(
    "0.7",
    "0.8",
    Some(
        "wlm.workload_group.node.cpu_cancellation_threshold value should not be less than \
         wlm.workload_group.node.cpu_rejection_threshold"
    )
)]
#[case::memory(
    "0.8",
    "0.7",
    Some(
        "wlm.workload_group.node.memory_cancellation_threshold value should not be less than \
         wlm.workload_group.node.memory_rejection_threshold"
    )
)]
fn searches_are_refused_before_others_are_stopped(
    #[case] cpu: &str,
    #[case] memory: &str,
    #[case] refusal: Option<&str>,
) {
    let checked = check_order(|name| {
        match name {
            CPU_CANCELLATION => cpu,
            MEMORY_CANCELLATION => memory,
            _ => "0.8",
        }
        .to_owned()
    });
    assert_eq!(reason(checked).as_deref(), refusal);
}

#[rstest]
#[case(Resource::Cpu, false, 0.1)]
#[case(Resource::Cpu, true, 0.2)]
#[case(Resource::Memory, false, 0.3)]
#[case(Resource::Memory, true, 0.4)]
fn each_resource_has_its_thresholds(
    #[case] resource: Resource,
    #[case] cancelled: bool,
    #[case] expected: f64,
) {
    let settings = Store::default();
    let set = json!({
        CPU_REJECTION: "0.1", CPU_CANCELLATION: "0.2", MEMORY_REJECTION: "0.3", MEMORY_CANCELLATION: "0.4",
    });
    settings.set_transient(set.as_object().expect("an object"));
    let found = threshold(&settings, resource, cancelled);
    assert!((found - expected).abs() < f64::EPSILON, "{found}");
}
