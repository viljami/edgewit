use rstest::rstest;
use serde_json::json;

use super::*;
use crate::node::Node;

fn reason(checked: Result<(), OpenSearchError>) -> Option<String> {
    checked.err().map(|refused| refused.reason().to_owned())
}

#[rstest]
#[case::enforced("enforced", Mode::Enforced)]
#[case::shouted("MONITOR_ONLY", Mode::MonitorOnly)]
#[case::mixed("Disabled", Mode::Disabled)]
fn a_mode_is_read_in_any_case(#[case] text: &str, #[case] expected: Mode) {
    assert_eq!(reason(check_mode(MODES, text)), None);
    assert_eq!(Mode::named(text), Some(expected));
    assert_eq!(expected.name(), text.to_ascii_lowercase());
}

#[test]
fn another_mode_is_refused() {
    let expected = Some("Invalid SearchBackpressureMode: enabled".to_owned());
    assert_eq!(reason(check_mode(MODES, "enabled")), expected);
}

#[rstest]
#[case::zero(0.0, Some("x must be > 0"))]
#[case::below(-1.0, Some("x must be > 0"))]
#[case::small(0.001, None)]
#[case::all(1.0, None)]
#[case::above(1.1, Some("x must be <= 1.0"))]
fn a_ratio_is_above_zero_and_up_to_one(#[case] number: f64, #[case] expected: Option<&str>) {
    let refused = reason(check_above_zero("x", number, 1.0));
    assert_eq!(refused.as_deref(), expected);
}

/// The pace of the whole searches and of the parts with `set`.
fn paces(set: &serde_json::Value) -> [String; 2] {
    let node = Node::default();
    node.settings
        .set_transient(set.as_object().expect("an object"));
    [WHOLE, PART].map(|names| format!("{:?}", names.pace(&node.settings)))
}

#[test]
fn the_older_names_hold_for_parts_without_newer_ones() {
    assert_eq!(
        paces(&json!({})),
        ["(0.1, 0.003, 5.0)", "(0.1, 0.003, 10.0)"]
    );
    let older = json!({OLD_RATIO: "0.2", OLD_RATE: "0.5", OLD_BURST: "2"});
    assert_eq!(paces(&older), ["(0.1, 0.003, 5.0)", "(0.2, 0.5, 2.0)"]);
    let both = json!({OLD_RATIO: "0.2", PART.ratio: "0.3", WHOLE.burst: "7"});
    assert_eq!(paces(&both), ["(0.1, 0.003, 7.0)", "(0.3, 0.003, 10.0)"]);
}

#[test]
fn what_a_task_may_use_is_set() {
    let node = Node::default();
    let set = json!({
        WHOLE.cpu: "7", WHOLE.elapsed: "8", WHOLE.memory: "0.5", WHOLE.variance: "3", WHOLE.window: "9",
    });
    node.settings
        .set_transient(set.as_object().expect("an object"));
    let expected = Limits {
        cpu: Duration::from_millis(7),
        elapsed: Duration::from_millis(8),
        bytes: 500.0,
        variance: 3.0,
    };
    assert_eq!(WHOLE.limits(&node.settings, 1000.0), expected);
    assert_eq!(WHOLE.window(&node.settings), 9);
    assert_eq!(PART.window(&node.settings), 100);
}
