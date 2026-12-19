use rstest::rstest;
use serde_json::{Value, json};

use super::{columns, hash_order, row, timestamp};
use crate::{mapping::Mappings, sql::parser::parse};

#[rstest]
#[case::small(&["b", "d", "f", "i", "k", "n", "o", "t", "ts"], &["b", "d", "t", "f", "i", "k", "n", "o", "ts"])]
#[case::grown(
    &["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa", "lambda", "mu", "nu", "xi", "t", "ip", "g"],
    &["zeta", "iota", "g", "ip", "nu", "delta", "mu", "theta", "epsilon", "xi", "lambda", "eta", "t", "alpha", "kappa", "beta", "gamma"],
)]
fn every_field_comes_in_java_hash_map_order(#[case] names: &[&str], #[case] expected: &[&str]) {
    let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();

    assert_eq!(hash_order(names), expected);
}

#[rstest]
#[case::whole(1_704_164_645_000, "2024-01-02 03:04:05")]
#[case::millis(1_704_164_645_120, "2024-01-02 03:04:05.12")]
fn timestamps_drop_trailing_zeros(#[case] millis: i64, #[case] shown: &str) {
    assert_eq!(timestamp(millis), shown);
}

#[test]
fn rows_show_each_value_in_its_column_type() {
    let mappings = Mappings::parse(&json!({"properties": {
        "ts": {"type": "date"}, "d": {"type": "double"}, "k": {"type": "keyword"}, "n": {"type": "long"},
        "o": {"properties": {"x": {"type": "keyword"}}}, "g": {"type": "geo_point"},
    }}))
    .unwrap_or_default();
    let select =
        parse("SELECT ts, d, k, n, o.x, g, o FROM a").unwrap_or_else(|error| panic!("{error:?}"));
    let columns = columns(&select, &mappings).unwrap_or_default();
    let source =
        json!({"ts": "2024-02-02", "d": 2, "k": 5, "n": ["7", 8], "o": {"x": "p"}, "g": "1,2"});

    assert_eq!(
        row(&columns, &source),
        vec![
            json!("2024-02-02 00:00:00"),
            json!(2.0),
            json!("5"),
            json!(7),
            json!("p"),
            json!({"lat": 1.0, "lon": 2.0}),
            json!({"x": "p"}),
        ]
    );
    assert_eq!(row(&columns, &json!({})), vec![Value::Null; 7]);
}
