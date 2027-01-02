use std::collections::BTreeSet;

use super::*;

fn reading(n: u64) -> Value {
    serde_json::from_str(&document(n)).unwrap()
}

#[test]
fn every_server_maps_the_fields_of_a_reading() {
    let names = |fields: &Value| -> BTreeSet<String> {
        fields.as_object().unwrap().keys().cloned().collect()
    };
    let sent = names(&reading(0));
    assert_eq!(sent.len(), 13);
    assert_eq!(names(&properties()), sent);
    let quickwit = field_mappings();
    let mut quickwit: BTreeSet<String> = quickwit
        .iter()
        .map(|field| field["name"].as_str().unwrap().to_owned())
        .collect();
    quickwit.insert("@timestamp".to_owned());
    assert_eq!(quickwit, sent);
}

#[test]
fn the_sensors_take_turns_every_20_seconds() {
    assert_eq!(document(41), document(41));
    let (first, next, last) = (reading(1), reading(21), reading(2_591_999));
    assert_eq!(first["mac"], "C0:FF:EE:00:00:01");
    assert_eq!(next["mac"], first["mac"]);
    assert_eq!(first["@timestamp"], 1_735_689_600);
    assert_eq!(next["@timestamp"], 1_735_689_620);
    // 20 seconds before the end of the 30 days, where the searches look back from.
    assert_eq!(last["@timestamp"], 1_738_281_580);
}

#[test]
fn the_values_are_those_of_a_house() {
    let bounds = [
        ("temperature", 16.9, 28.1),
        ("humidity", 36.9, 54.1),
        ("battery", 2.8, 3.02),
        ("pressure", 100_399.0, 102_211.0),
        ("rssi", -95.0, -60.0),
        ("sequence", 0.0, 65_535.0),
    ];
    for n in (0..2_592_000).step_by(9_973) {
        let reading = reading(n);
        for (field, low, high) in bounds {
            let value = reading[field].as_f64().unwrap();
            assert!((low..=high).contains(&value), "{field} of {n}: {value}");
        }
        assert!(reading["pressure"].is_i64(), "{reading}");
    }
}

#[test]
fn noise_differs_from_reading_to_reading() {
    let seen: BTreeSet<u64> = (0..1000).map(|n| noise(n).to_bits()).collect();
    assert_eq!(seen.len(), 1000);
    assert!((0..1000).all(|n| (0.0..=1.0).contains(&noise(n))));
}
