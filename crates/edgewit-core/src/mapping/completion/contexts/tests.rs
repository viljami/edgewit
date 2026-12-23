use serde_json::json;

use super::{ContextKind, MOST, parse};

/// The lengths that OpenSearch 3.10.1 has for distances.
#[test]
fn a_distance_is_the_length_of_a_geohash() {
    let lengths = [
        ("0.01m", 12),
        ("0.03m", 12),
        ("0.05m", 12),
        ("0.1m", 11),
        ("0.3m", 10),
        ("1m", 10),
        ("2m", 9),
        ("4m", 9),
        ("5m", 9),
        ("10m", 8),
        ("20m", 8),
        ("40m", 8),
        ("100m", 7),
        ("150m", 7),
        ("300m", 6),
        ("600m", 6),
        ("1000m", 6),
        ("1500m", 6),
        ("3000m", 5),
        ("5000m", 5),
        ("10000m", 4),
        ("20000m", 4),
        ("40000m", 4),
        ("100000m", 3),
        ("150000m", 3),
        ("300000m", 2),
        ("600000m", 2),
        ("1000000m", 2),
        ("2000000m", 1),
        ("5000000m", 1),
        ("40000000m", 1),
    ];
    for (distance, length) in lengths {
        let contexts = json!({"name": "g", "type": "geo", "precision": distance});

        let parsed = parse(&contexts).unwrap();

        assert_eq!(parsed[0].kind, ContextKind::Geo(length), "{distance}");
    }
}

#[test]
fn a_field_has_at_most_255_contexts() {
    let context = json!({"name": "c", "type": "category"});

    assert_eq!(
        parse(&json!(vec![context.clone(); MOST])).unwrap().len(),
        MOST
    );

    let err = parse(&json!(vec![context; MOST + 1])).unwrap_err();
    assert_eq!(
        err.reason,
        "Maximum of 10 context types are supported was: 256"
    );
}
