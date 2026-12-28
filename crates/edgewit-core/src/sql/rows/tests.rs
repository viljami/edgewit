use rstest::rstest;
use serde_json::{Value, json};

use super::{HIGHLIGHTED, columns, every, hash_order, row, timestamp};
use crate::{
    mapping::Mappings,
    sql::{
        expression::{Context, Dialect},
        parser::select_of,
    },
};

#[test]
fn every_field_comes_in_java_hash_map_order() {
    let names = ["ts", "f", "d", "t", "b"].map(str::to_owned).to_vec();

    assert_eq!(hash_order(names), ["b", "d", "t", "f", "ts"]);
}

/// `*` shows a copy of the map, whose table is smaller for up to six fields.
#[rstest]
#[case::three_in_one_place(&["w", "k", "id"], &["id", "k", "w"])]
#[case::three(&["v", "k", "id"], &["v", "id", "k"])]
#[case::five(&["id", "t", "u", "k", "d"], &["id", "k", "d", "t", "u"])]
#[case::seven(&["id", "t", "u", "k", "d", "a", "b"], &["a", "b", "d", "t", "u", "id", "k"])]
fn every_field_is_shown_in_the_order_of_a_copy(#[case] names: &[&str], #[case] shown: &[&str]) {
    let fields: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| ((*name).to_owned(), json!({"type": "long"})))
        .collect();
    let mappings = Mappings::parse(&json!({"properties": fields})).unwrap_or_default();

    assert_eq!(every(&mappings), shown);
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
    let select = select_of("SELECT ts, d, k, n, o.x, g, o FROM a");
    let columns = columns(&select, &mappings).unwrap_or_default();
    let source =
        json!({"ts": "2024-02-02", "d": 2, "k": 5, "n": ["7", 8], "o": {"x": "p"}, "g": "1,2"});

    assert_eq!(
        row(&columns, &source, &Context::new(Dialect::Sql)),
        Ok(vec![
            json!("2024-02-02 00:00:00"),
            json!(2.0),
            json!("5"),
            json!(["7", 8]),
            json!("p"),
            json!({"lat": 1.0, "lon": 2.0}),
            json!({"x": "p"}),
        ])
    );
    assert_eq!(
        row(&columns, &json!({}), &Context::new(Dialect::Sql)),
        Ok(vec![Value::Null; 7])
    );
}

/// A field shows every value it has, and objects that are `nested` are a list even where there is one, as OpenSearch 3.10
/// shows them.
#[rstest]
#[case::numbers_as_written("n", json!({"n": ["7", 8.6]}), json!(["7", 8.6]))]
#[case::one_in_a_list("n", json!({"n": [7]}), json!([7]))]
#[case::none_in_a_list("n", json!({"n": []}), Value::Null)]
#[case::with_a_null("k", json!({"k": ["a", null]}), json!(["a", null]))]
#[case::dates("ts", json!({"ts": ["2024-01-01", 0]}), json!(["2024-01-01 00:00:00", "1970-01-01 00:00:00"]))]
#[case::points("g", json!({"g": ["1,2", "3,4"]}), json!([{"lat": 1.0, "lon": 2.0}, {"lat": 3.0, "lon": 4.0}]))]
#[case::objects("o", json!({"o": [{"x": "p"}, {"x": "q"}]}), json!([{"x": "p"}, {"x": "q"}]))]
#[case::of_the_first_object("o.x", json!({"o": [{"x": ["p", "q"]}, {"x": "r"}]}), json!(["p", "q"]))]
#[case::nested("l", json!({"l": {"y": 1}}), json!([{"y": 1}]))]
#[case::nested_ones("l", json!({"l": [{"y": 1}, {"y": 2}]}), json!([{"y": 1}, {"y": 2}]))]
#[case::nested_in_an_empty_list("l", json!({"l": []}), Value::Null)]
#[case::a_point_in_a_list("g", json!({"g": [1.0, 2.0]}), json!({"lat": 2.0, "lon": 1.0}))]
#[case::no_nested_one("l", json!({"l": null}), Value::Null)]
fn a_field_shows_every_value(#[case] field: &str, #[case] source: Value, #[case] expected: Value) {
    let mappings = Mappings::parse(&json!({"properties": {
        "ts": {"type": "date"}, "k": {"type": "keyword"}, "n": {"type": "long"}, "g": {"type": "geo_point"},
        "o": {"properties": {"x": {"type": "keyword"}}},
        "l": {"type": "nested", "properties": {"y": {"type": "long"}}},
    }}))
    .unwrap_or_default();
    let select = select_of(&format!("SELECT {field} FROM a"));
    let columns = columns(&select, &mappings).unwrap_or_default();

    let found = row(&columns, &source, &Context::new(Dialect::Sql));

    assert_eq!(found, Ok(vec![expected]));
}

/// What is computed from a field takes the first of its values.
#[test]
fn an_expression_takes_the_first_value() {
    let select = select_of("SELECT n + 1, upper(k) FROM a");
    let columns = columns(&select, &mappings()).unwrap_or_default();
    let source = json!({"n": [7, 8], "k": ["a", "b"]});

    let found = row(&columns, &source, &Context::new(Dialect::Sql));

    assert_eq!(found, Ok(vec![json!(8), json!("A")]));
}

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "long"}, "ts": {"type": "date"},
    }}))
    .unwrap_or_default()
}

#[test]
fn expression_columns_are_named_as_written_and_computed() {
    let select = select_of("SELECT upper(k) AS u, n + 1, length(k) FROM i");

    let found = columns(&select, &mappings());

    let found = found.unwrap_or_default();
    let names: Vec<(&str, Option<&str>)> = found
        .iter()
        .map(|column| (column.name.as_str(), column.alias.as_deref()))
        .collect();
    assert_eq!(
        names,
        [
            ("upper(k)", Some("u")),
            ("n + 1", None),
            ("length(k)", None)
        ]
    );
    assert_eq!(
        row(
            &found,
            &json!({"k": "ab", "n": "4"}),
            &Context::new(Dialect::Sql)
        ),
        Ok(vec![json!("AB"), json!(5), json!(2)])
    );
}

#[test]
fn a_field_alias_shows_the_values_of_its_field() {
    let mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "long"}, "a": {"type": "alias", "path": "n"},
    }}))
    .unwrap_or_default();
    let source = json!({"n": 7});

    for (statement, expected) in [
        ("SELECT a FROM i", json!([7])),
        ("SELECT a + 1 FROM i", json!([8])),
        ("SELECT * FROM i", json!([7, 7])),
    ] {
        let columns = columns(&select_of(statement), &mappings).unwrap_or_default();
        assert_eq!(
            json!(row(&columns, &source, &Context::new(Dialect::Sql)).unwrap_or_default()),
            expected,
            "{statement}"
        );
        assert_eq!(columns[0].schema()["type"], "long");
    }
}

#[rstest]
#[case::a_field("SELECT t.raw FROM i", json!(["Ann"]))]
#[case::in_an_object("SELECT o.t.raw FROM i", json!(["Bea"]))]
#[case::computed("SELECT upper(t.raw), length(o.t.raw) FROM i", json!(["ANN", 3]))]
#[case::in_a_flat_object("SELECT f.t FROM i", json!(["Cid"]))]
fn a_multi_field_has_the_value_of_its_field(#[case] statement: &str, #[case] expected: Value) {
    let named = json!({"type": "text", "fields": {"raw": {"type": "keyword"}}});
    let mappings = Mappings::parse(&json!({"properties": {
        "t": named, "o": {"properties": {"t": named}}, "f": {"type": "flat_object"},
    }}))
    .unwrap();
    let columns = columns(&select_of(statement), &mappings).unwrap();
    let source = json!({"t": "Ann", "o": {"t": "Bea"}, "f": {"t": "Cid"}});

    let row = row(&columns, &source, &Context::new(Dialect::Sql)).unwrap();

    assert_eq!(Value::from(row), expected);
}

/// A field gives the list of its parts, a pattern an object of such lists.
#[rstest]
#[case::a_field("highlight(t)", "nested", json!(["<em>a</em>"]))]
#[case::a_pattern("highlight('t*')", "object", json!({"t": ["<em>a</em>"]}))]
#[case::every_field("highlight(*)", "object", json!({"t": ["<em>a</em>"], "u": ["b"]}))]
fn a_highlight_reads_the_parts_of_a_hit(
    #[case] shown: &str,
    #[case] kind: &str,
    #[case] expected: Value,
) {
    let mappings = Mappings::parse(&json!({"properties": {"t": {"type": "text"}}})).unwrap();
    let columns = columns(&select_of(&format!("SELECT {shown} FROM i")), &mappings).unwrap();
    let source = json!({"t": "a", HIGHLIGHTED: {"t": ["<em>a</em>"], "u": ["b"]}});

    let row = row(&columns, &source, &Context::new(Dialect::Sql)).unwrap();

    assert_eq!(row, [expected]);
    assert_eq!(columns[0].schema()["type"], kind);
}
