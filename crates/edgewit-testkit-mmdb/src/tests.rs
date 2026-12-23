use std::net::IpAddr;

use maxminddb::Reader;
use serde_json::{Value, json};

use super::database;

fn looked_up(reader: &Reader<Vec<u8>>, address: &str) -> (Option<Value>, String) {
    let found = reader.lookup(address.parse::<IpAddr>().unwrap()).unwrap();
    (
        found.decode().unwrap(),
        found.network().unwrap().to_string(),
    )
}

#[test]
fn a_reader_finds_what_was_written() {
    let long = "x".repeat(100);
    let first = json!({"text": long, "list": [1, 2.5, true, false], "map": {"a": {"b": "c"}}});
    let bytes = database(
        "Test-City",
        &[
            ("81.2.69.0/24", first.clone()),
            ("81.2.70.7/32", json!("one")),
            ("2001:db8::/33", json!(70_000)),
        ],
    );
    let reader = Reader::from_source(bytes).unwrap();
    assert_eq!(reader.metadata().database_type, "Test-City");
    assert_eq!(reader.metadata().ip_version, 6);
    reader.verify().unwrap();
    let cases = [
        ("81.2.69.255", Some(first), "81.2.69.0/24"),
        ("81.2.70.7", Some(json!("one")), "81.2.70.7/32"),
        ("81.2.70.6", None, "81.2.70.6/32"),
        ("2001:db8:7fff::1", Some(json!(70_000)), "2001:db8::/33"),
        ("2001:db8:8000::1", None, "2001:db8:8000::/33"),
    ];
    for (address, value, network) in cases {
        assert_eq!(
            looked_up(&reader, address),
            (value, network.to_owned()),
            "{address}"
        );
    }
}

#[test]
#[should_panic(expected = "8.8.8.8/32 lies inside another")]
fn a_network_inside_another_is_refused() {
    let _ = database("T", &[("8.8.8.0/24", json!(1)), ("8.8.8.8/32", json!(2))]);
}
