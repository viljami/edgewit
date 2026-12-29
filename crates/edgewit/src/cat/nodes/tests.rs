//! What `_cat/nodes` makes of the report of a node.

use rstest::rstest;
use serde_json::json;

use super::*;

/// The report of a node with `available` of 3,000 bytes of disk left.
fn report(available: u64) -> Report {
    Report {
        version: "3.10.1".to_owned(),
        build: Some("abc".to_owned()),
        pid: Some(7),
        started: Some(0),
        stats: json!({
            "breakers": {"parent": {"estimated_size_in_bytes": 512, "limit_size_in_bytes": 2048}},
            "os": {
                "mem": {"total_in_bytes": 4096, "used_in_bytes": 1024, "used_percent": 26},
                "cpu": {"percent": 12, "load_average": {"1m": 0.5, "5m": 1.257}},
            },
            "process": {"open_file_descriptors": 30, "max_file_descriptors": 400},
            "fs": {"total": {"total_in_bytes": 3000, "available_in_bytes": available}},
            "indices": {"get": {"total": 9}},
        }),
        ..Report::default()
    }
}

#[rstest]
#[case::process("pid", Cell::Number(7))]
#[case::version("version", "3.10.1".into())]
#[case::kind("type", "edgewit".into())]
#[case::build("build", "abc".into())]
#[case::disk("disk.total", Cell::Bytes(3000))]
#[case::free("disk.avail", Cell::Bytes(1000))]
#[case::used("disk.used", Cell::Bytes(2000))]
#[case::used_part("disk.used_percent", "66.67".into())]
#[case::heap("heap.current", Cell::Bytes(512))]
#[case::heap_limit("heap.max", Cell::Bytes(2048))]
#[case::heap_part("heap.percent", Cell::Number(25))]
#[case::memory("ram.current", Cell::Bytes(1024))]
#[case::memory_limit("ram.max", Cell::Bytes(4096))]
#[case::memory_part("ram.percent", Cell::Number(26))]
#[case::files("file_desc.current", Cell::Number(30))]
#[case::file_limit("file_desc.max", Cell::Number(400))]
#[case::file_part("file_desc.percent", Cell::Number(7))]
#[case::processors("cpu", Cell::Number(12))]
#[case::load("load_1m", "0.50".into())]
#[case::load_rounded("load_5m", "1.26".into())]
#[case::no_scripts("script.compilations", Cell::Number(0))]
#[case::a_counter("get.total", Cell::Number(9))]
fn a_column_shows_what_the_node_reports(#[case] column: &str, #[case] shown: Cell) {
    assert_eq!(reported(&report(1000), column), Some(shown));
}

#[rstest]
#[case::empty(3000, "0.00")]
#[case::a_little(2999, "0.03")]
#[case::one_in_a_hundred(2970, "1.00")]
#[case::full(0, "100.00")]
fn the_disk_in_use_has_two_decimals(#[case] available: u64, #[case] shown: &str) {
    let used = reported(&report(available), "disk.used_percent");
    assert_eq!(used, Some(shown.into()));
}

#[rstest]
#[case::load("load_15m")]
#[case::java("jdk")]
#[case::unknown("ship")]
fn a_column_without_a_value_is_empty(#[case] column: &str) {
    assert_eq!(reported(&report(0), column), None);
}

/// A node of an earlier version reports less.
#[rstest]
#[case::process("pid")]
#[case::build("build")]
#[case::started("uptime")]
#[case::disk("disk.used_percent")]
#[case::heap("heap.percent")]
fn a_node_that_does_not_say_has_an_empty_cell(#[case] column: &str) {
    assert_eq!(reported(&Report::default(), column), None);
}

#[test]
fn the_uptime_counts_from_the_start() {
    let started = Some(now_millis() - 60_000);
    let of = Report {
        started,
        ..report(0)
    };
    let Some(Cell::Millis(up)) = reported(&of, "uptime") else {
        panic!("no uptime");
    };
    assert!((60_000..120_000).contains(&up), "{up}");
}
