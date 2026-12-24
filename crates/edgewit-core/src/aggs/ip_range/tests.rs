use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::tests::{cause, kind_of};

fn ranges(given: &Value) -> IpRanges {
    match kind_of("ip_range", &json!({"field": "ip", "ranges": given})) {
        Ok(AggKind::IpRange(ranges)) => ranges,
        other => panic!("{other:?}"),
    }
}

fn keys(ranges: &IpRanges) -> Vec<String> {
    ranges.shown().map(|(key, _)| key).collect()
}

#[test]
fn ranges_show_by_their_bounds() {
    let found = ranges(&json!([
        {"from": "10.0.0.5"}, {"from": "10.0.0.1"}, {"from": "10.0.0.1", "to": "10.0.0.8"}, {"to": "10.0.0.5"}, {},
    ]));

    let expected = [
        "*-10.0.0.5",
        "*-*",
        "10.0.0.1-10.0.0.8",
        "10.0.0.1-*",
        "10.0.0.5-*",
    ];
    assert_eq!(keys(&found), expected);
}

#[rstest]
#[case::inside("10.0.0.0/30", "10.0.0.3", true)]
#[case::past_the_end("10.0.0.0/30", "10.0.0.4", false)]
#[case::before("10.0.0.4/30", "10.0.0.3", false)]
#[case::every_address("::/0", "ffff::", true)]
fn a_block_takes_its_addresses(#[case] mask: &str, #[case] address: &str, #[case] expected: bool) {
    let found = ranges(&json!([{"mask": mask}]));
    let value = Val::Text(ip::encode(address).unwrap().into());

    assert_eq!(found.takes(0, std::slice::from_ref(&value)), expected);
    assert!(!found.takes(1, &[value]));
}

#[rstest]
#[case::no_address(json!({"from": "x"}), "'x' is not an IP string literal.")]
#[case::no_prefix(json!({"mask": "10.0.0.0"}), "Expected [ip/prefix] but was [10.0.0.0]")]
#[case::prefix(json!({"mask": "10.0.0.0/x"}), "For input string: \"x\"")]
#[case::long_prefix(
    json!({"mask": "10.0.0.0/33"}),
    "Illegal prefix length [33] in [10.0.0.0/33]. Must be 0-32 for IPv4 ranges, 0-128 for IPv6 ranges"
)]
#[case::other(json!({"foo": "x"}), "Unexpected ip range parameter: [foo]")]
#[case::text(json!("x"), "[ranges] must contain objects, but hit a VALUE_STRING")]
fn a_bad_range_is_refused(#[case] range: Value, #[case] why: &str) {
    let refused = kind_of("ip_range", &json!({"field": "ip", "ranges": [range]}));

    assert_eq!(cause(refused), why);
}
