use rstest::rstest;
use serde_json::{Value, json};

use super::{Entry, Place, check, fields, is_number, place, shown};
use crate::{
    error::IndexError,
    fields::{self as documents, Indexed},
    mapping::Mappings,
    search::{request, sort::SortField},
    settings::IndexSettings,
};

fn mappings() -> Mappings {
    let mapping = json!({"properties": {
        "n": {"type": "integer"}, "l": {"type": "long"}, "f": {"type": "float"}, "k": {"type": "keyword"},
        "d": {"type": "date"}, "dn": {"type": "date_nanos"}, "b": {"type": "boolean"}, "ip": {"type": "ip"},
        "t": {"type": "text", "fields": {"k": {"type": "keyword"}}}, "tf": {"type": "text", "fielddata": true},
        "a": {"type": "alias", "path": "n"}, "o": {"properties": {"n": {"type": "long"}}},
        "ne": {"type": "nested", "properties": {"n": {"type": "long"}}}, "g": {"type": "geo_point"},
        "nd": {"type": "long", "doc_values": false}, "hf": {"type": "half_float"}, "ul": {"type": "unsigned_long"},
        "sf": {"type": "scaled_float", "scaling_factor": 10}, "w": {"type": "wildcard"}, "r": {"type": "ip_range"},
        "c": {"type": "constant_keyword", "value": "x"}, "tc": {"type": "token_count", "analyzer": "standard"},
        "fo": {"type": "flat_object"}, "v": {"type": "version"},
    }});
    Mappings::parse(&mapping).unwrap()
}

fn entries(sort: &Value) -> Vec<Entry> {
    let settings = IndexSettings::parse(&json!({ "sort": sort })).unwrap();
    settings.sorted.entries().unwrap()
}

/// What OpenSearch 3.10.1 answers.
#[rstest]
#[case::whole("n", None)]
#[case::float("f", None)]
#[case::keyword("k", None)]
#[case::date("d", None)]
#[case::nanos("dn", None)]
#[case::flag("b", None)]
#[case::address("ip", None)]
#[case::of_a_text("t.k", None)]
#[case::other_name("a", None)]
#[case::in_an_object("o.n", None)]
#[case::words("tc", None)]
#[case::version("v", None)]
#[case::missing("zz", Some("unknown index sort field:[zz]"))]
#[case::object("o", Some("unknown index sort field:[o]"))]
#[case::objects("ne", Some("unknown index sort field:[ne]"))]
#[case::score("_score", Some("unknown index sort field:[_score]"))]
#[case::id("_id", Some("invalid index sort field:[_id]"))]
#[case::half("hf", Some("invalid index sort field:[hf]"))]
#[case::unsigned("ul", Some("invalid index sort field:[ul]"))]
#[case::scaled("sf", Some("invalid index sort field:[sf]"))]
#[case::wildcard("w", Some("invalid index sort field:[w]"))]
#[case::constant("c", Some("invalid index sort field:[c]"))]
#[case::range("r", Some("invalid index sort field:[r]"))]
#[case::text_in_memory("tf", Some("invalid index sort field:[tf]"))]
#[case::flat("fo", Some("invalid index sort field:[fo]"))]
#[case::nested(
    "ne.n",
    Some("index sorting on nested fields is not supported: found nested sort field [ne.n] in [i]")
)]
#[case::place(
    "g",
    Some(
        "can't sort on geo_point field without using specific sorting feature, like geo_distance"
    )
)]
fn fields_that_order_an_index(#[case] field: &str, #[case] reason: Option<&str>) {
    let checked = check(&entries(&json!({ "field": field })), &mappings(), "i");
    assert_eq!(
        checked,
        reason.map_or(Ok(()), |reason| Err(IndexError::illegal_argument(reason)))
    );
}

#[rstest]
#[case::text(
    "t",
    "Text fields are not optimised for operations that require per-document field data"
)]
#[case::no_column(
    "nd",
    "Can't load fielddata on [nd] because fielddata is unsupported on fields of type [long]."
)]
fn fields_without_values(#[case] field: &str, #[case] cause: &str) {
    let error = check(&entries(&json!({ "field": field })), &mappings(), "i").unwrap_err();
    let reason = format!("docvalues not found for index sort field:[{field}]");
    assert_eq!(error.reason, reason);
    let found = error.detail.unwrap().caused_by.unwrap().reason;
    assert!(found.starts_with(cause), "{found}");
}

/// The numbers of the documents of `sources`, in the order of an index with `sort`.
fn ordered(sort: &Value, sources: &[Value]) -> Vec<usize> {
    let mappings = mappings();
    let kept = fields(&entries(sort), &mappings).unwrap();
    let mut places: Vec<(Vec<u8>, usize)> = sources
        .iter()
        .enumerate()
        .map(|(number, source)| {
            let values = documents::indexed(&mappings, "1", &source.to_string());
            let bytes = match place(&kept, &values) {
                Place::Number(number) => number.to_be_bytes().to_vec(),
                Place::Bytes(bytes) => bytes,
            };
            (bytes, number)
        })
        .collect();
    places.sort();
    places.into_iter().map(|(_, number)| number).collect()
}

#[rstest]
#[case::whole(json!({"field": "l"}), json!([{"l": 1}, {"l": -1}, {}, {"l": 0}, {"l": i64::MIN}]), &[4, 1, 3, 0, 2])]
#[case::whole_descending(json!({"field": "l", "order": "desc"}), json!([{"l": 1}, {"l": -1}, {}, {"l": 0}]), &[0, 3, 1, 2])]
#[case::missing_first(json!({"field": "n", "missing": "_first"}), json!([{"n": 1}, {"n": -1}, {}]), &[2, 1, 0])]
#[case::missing_first_descending(json!({"field": "n", "missing": "_first", "order": "desc"}), json!([{"n": 1}, {"n": -1}, {}]), &[2, 0, 1])]
#[case::fractions(json!({"field": "f"}), json!([{"f": 1.5}, {"f": -1.5}, {"f": 0}, {"f": -1e10}, {}, {"f": 1e10}]), &[3, 1, 2, 0, 5, 4])]
#[case::flags(json!({"field": "b", "order": "desc"}), json!([{"b": false}, {"b": true}, {}]), &[1, 0, 2])]
#[case::dates(json!({"field": "d"}), json!([{"d": "2020-01-01"}, {"d": "1960-01-01"}]), &[1, 0])]
#[case::nanos(json!({"field": "dn"}), json!([{"dn": "2020-01-01T00:00:00.000000002Z"}, {"dn": "2020-01-01T00:00:00.000000001Z"}]), &[1, 0])]
#[case::addresses(json!({"field": "ip"}), json!([{"ip": "10.0.0.10"}, {"ip": "10.0.0.2"}, {}, {"ip": "9.9.9.9"}]), &[3, 1, 0, 2])]
#[case::smallest(json!({"field": "n"}), json!([{"n": [5, 1]}, {"n": 2}]), &[0, 1])]
#[case::largest(json!({"field": "n", "mode": "max"}), json!([{"n": [5, 1]}, {"n": 2}]), &[1, 0])]
#[case::largest_descending(json!({"field": "n", "order": "desc"}), json!([{"n": 2}, {"n": [5, 1]}]), &[1, 0])]
#[case::smallest_descending(json!({"field": "n", "order": "desc", "mode": "min"}), json!([{"n": [5, 1]}, {"n": 2}]), &[1, 0])]
#[case::texts(json!({"field": "k"}), json!([{"k": "b"}, {}, {"k": "ab"}, {"k": "a"}, {"k": ""}, {"k": "a\0"}, {"k": "é"}]), &[4, 3, 5, 2, 0, 6, 1])]
#[case::texts_descending(json!({"field": "k", "order": "desc"}), json!([{"k": "b"}, {}, {"k": "ab"}, {"k": "a"}, {"k": ""}, {"k": "a\0"}]), &[0, 2, 5, 3, 4, 1])]
#[case::no_text_first(json!({"field": "k", "order": "desc", "missing": "_first"}), json!([{"k": "b"}, {}, {"k": "c"}]), &[1, 2, 0])]
#[case::versions(json!({"field": "v"}), json!([{"v": "10.0.0"}, {}, {"v": "2.0.0"}, {"v": "2.0.0-rc.1"}]), &[3, 2, 0, 1])]
#[case::two(json!({"field": ["k", "n"], "order": ["asc", "desc"]}), json!([{"k": "a", "n": 1}, {"k": "a\0", "n": 9}, {"k": "a", "n": 2}, {"n": 3}, {"k": "", "n": 0}]), &[4, 2, 0, 1, 3])]
#[case::two_descending(json!({"field": ["k", "k"], "order": ["desc", "asc"]}), json!([{"k": "a"}, {"k": "ab"}, {"k": "a\0b"}]), &[1, 2, 0])]
#[case::number_first(json!({"field": ["n", "k"]}), json!([{"n": 2, "k": "a"}, {"n": -1, "k": "b"}, {"n": -1, "k": "a"}]), &[2, 1, 0])]
fn documents_come_in_order(
    #[case] sort: Value,
    #[case] sources: Value,
    #[case] expected: &[usize],
) {
    assert_eq!(ordered(&sort, sources.as_array().unwrap()), expected);
}

#[rstest]
#[case::one_number(json!({"field": "n"}), true)]
#[case::one_text(json!({"field": "k"}), false)]
#[case::one_address(json!({"field": "ip"}), false)]
#[case::two_numbers(json!({"field": ["n", "f"]}), false)]
fn one_number_is_its_own_key(#[case] sort: Value, #[case] expected: bool) {
    let kept = fields(&entries(&sort), &mappings()).unwrap();
    assert_eq!(is_number(&kept), expected);
    let numbers = matches!(
        place(&kept, &[(String::new(), Indexed::Long(1))]),
        Place::Number(_)
    );
    assert_eq!(numbers, expected);
}

/// A sort goes with an index when it starts as the index does, or is shorter.
#[rstest]
#[case::same(json!([{"n": "asc"}, {"k": {"order": "desc"}}]), true)]
#[case::start(json!([{"n": "asc"}]), true)]
#[case::by_place(json!([{"n": "asc"}, "_doc"]), true)]
#[case::by_place_only(json!(["_doc"]), true)]
#[case::by_place_from_the_end(json!([{"n": "asc"}, {"_doc": "desc"}]), false)]
#[case::other_name(json!([{"a": "asc"}]), true)]
#[case::mode_of_its_own(json!([{"n": {"order": "asc", "mode": "min"}}]), true)]
#[case::missing_as_the_end(json!([{"n": {"order": "asc", "missing": i32::MAX}}]), true)]
#[case::other_field(json!([{"l": "asc"}]), false)]
#[case::second(json!([{"k": "desc"}]), false)]
#[case::descending(json!([{"n": "desc"}]), false)]
#[case::largest(json!([{"n": {"order": "asc", "mode": "max"}}]), false)]
#[case::missing_first(json!([{"n": {"order": "asc", "missing": "_first"}}]), false)]
#[case::text_missing_first(json!([{"n": "asc"}, {"k": {"order": "desc", "missing": "_first"}}]), false)]
#[case::longer(json!([{"n": "asc"}, {"k": {"order": "desc"}}, {"l": "asc"}]), false)]
#[case::as_a_fraction(json!([{"n": {"order": "asc", "numeric_type": "double"}}]), false)]
fn a_sort_that_follows(#[case] sort: Value, #[case] expected: bool) {
    let mappings = mappings();
    let kept = json!({"field": ["n", "k"], "order": ["asc", "desc"]});
    let kept = fields(&entries(&kept), &mappings).unwrap();
    let body = json!({ "sort": sort }).to_string();
    let body = request::body(body.as_bytes()).unwrap();
    let request = request::search(body.as_ref(), None, None).unwrap();
    let asked = SortField::kept(&request.sort, &mappings).unwrap();
    assert_eq!(SortField::follow(&kept, &asked), expected);
}

/// What OpenSearch 3.10.1 shows, for an ascending order, a descending one and both with the documents without a value first.
#[rstest]
#[case::whole("n", "2147483647", "-2147483648")]
#[case::flag("b", "2147483647", "-2147483648")]
#[case::words("tc", "2147483647", "-2147483648")]
#[case::long("l", "9223372036854775807", "-9223372036854775808")]
#[case::date("d", "9223372036854775807", "-9223372036854775808")]
#[case::nanos("dn", "9223372036854775807", "-9223372036854775808")]
#[case::float("f", "Infinity", "-Infinity")]
#[case::text("k", "SortField.STRING_LAST", "SortField.STRING_FIRST")]
#[case::address("ip", "SortField.STRING_LAST", "SortField.STRING_FIRST")]
fn what_segments_show(#[case] field: &str, #[case] last: &str, #[case] first: &str) {
    let shown = |sort: Value| {
        let mut mappings = mappings();
        mappings.order = entries(&sort).into();
        shown(&mappings)
    };
    let one = |mode: &str, missing: &str, reverse: bool| {
        vec![json!({"field": field, "mode": mode, "missing": missing, "reverse": reverse})]
    };
    let missing = "_first";
    assert_eq!(shown(json!({ "field": field })), one("min", last, false));
    assert_eq!(
        shown(json!({"field": field, "order": "desc"})),
        one("max", first, true)
    );
    let largest = json!({"field": field, "mode": "max", "missing": missing});
    assert_eq!(shown(largest), one("max", first, false));
    let smallest = json!({"field": field, "order": "desc", "mode": "min", "missing": missing});
    assert_eq!(shown(smallest), one("min", last, true));
}

#[test]
fn segments_show_a_field_under_its_own_name() {
    let mut mappings = mappings();
    mappings.order = entries(&json!({"field": "a"})).into();
    assert_eq!(shown(&mappings)[0]["field"], "n");
}
