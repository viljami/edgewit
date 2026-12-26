use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{super::Marker, positive};
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    json_tree,
    mapping::Mappings,
    search::{highlight, query},
    settings::IndexSettings,
};

fn parsed(options: &Value) -> Result<highlight::Highlight, IndexError> {
    let mut body = json!({"highlight": {"fields": {"t": {}, "o": {}, "v": {}, "k": {}}}});
    for (name, value) in options.as_object().unwrap() {
        body["highlight"][name] = value.clone();
    }
    let body = json_tree::parse(&body.to_string()).unwrap();
    highlight::parse(&body.fields().unwrap()[0])
}

/// What is marked of `two` in an index whose limit is `longest`.
fn marked(longest: Option<u32>, options: &Value, source: &Value) -> Result<Value, String> {
    let mappings = json!({"properties": {
        "t": {"type": "text"}, "o": {"type": "text", "index_options": "offsets"},
        "v": {"type": "text", "term_vector": "with_offsets"}, "k": {"type": "keyword"},
    }});
    let settings = json!({"highlight.max_analyzed_offset": longest});
    let mut meta = IndexMeta::new("shop").unwrap();
    meta.mappings = Mappings::parse(&mappings).unwrap();
    meta.settings = IndexSettings::parse(&settings).unwrap();
    let query = json!({"multi_match": {"query": "two", "fields": ["t", "o", "v", "k"]}});
    let query = query::parse(&json_tree::parse(&query.to_string()).unwrap()).unwrap();
    let highlight = parsed(options).unwrap();
    let mut hit = Map::new();
    let marker = Marker::of(&highlight, &query, &meta);
    marker
        .mark((source, 7), &mut hit)
        .map_err(|err| err.reason)?;
    Ok(hit.remove("highlight").unwrap_or_default())
}

#[rstest]
#[case::before(3, json!("one two"), Value::Null)]
#[case::at_its_start(4, json!("one two"), json!({"t": ["one <em>two</em>"]}))]
#[case::each_value_has_its_own_places(3, json!(["aa two", "bb two"]), json!({"t": ["aa <em>two</em>", "bb <em>two</em>"]}))]
#[case::in_units_of_java(3, json!("𝄞𝄞 two"), Value::Null)]
#[case::in_units_of_java_at_its_start(5, json!("𝄞𝄞 two"), json!({"t": ["𝄞𝄞 <em>two</em>"]}))]
#[case::not_in_bytes(4, json!("äää two"), json!({"t": ["äää <em>two</em>"]}))]
fn words_up_to_a_place(#[case] last: i32, #[case] text: Value, #[case] expected: Value) {
    let options = json!({"max_analyzer_offset": last});
    assert_eq!(marked(None, &options, &json!({"t": text})), Ok(expected));
}

/// OpenSearch reads the places of these fields from its index, however long the value is.
#[rstest]
#[case::by_the_index(json!({}))]
#[case::by_the_request(json!({"max_analyzer_offset": 2}))]
fn a_field_with_places_has_no_limit(#[case] options: Value) {
    let source = json!({"o": "one two", "v": "one two"});
    let expected = json!({"o": ["one <em>two</em>"], "v": ["one <em>two</em>"]});
    assert_eq!(marked(Some(5), &options, &source), Ok(expected));
}

#[rstest]
#[case::as_long(7, json!({}), json!({"t": "one two"}), None)]
#[case::longer(6, json!({}), json!({"t": "one two"}), Some("The length of [t] field of [7] doc of [shop] index has exceeded [6]"))]
#[case::a_keyword(2, json!({}), json!({"k": "two"}), Some("The length of [k] field of [7] doc of [shop] index has exceeded [2]"))]
#[case::together_as_long(7, json!({}), json!({"t": ["two", "two"]}), None)]
#[case::together_longer(6, json!({}), json!({"t": ["two", "two"]}), Some("The length of [t] field of [7] doc of [shop] index has exceeded [6]"))]
#[case::the_request_says_how_far(6, json!({"max_analyzer_offset": 6}), json!({"t": "one two"}), None)]
#[case::the_request_goes_too_far(6, json!({"max_analyzer_offset": 7}), json!({"t": "one two"}), Some("max_analyzer_offset has exceeded [6]"))]
#[case::too_far_in_a_field_with_places(6, json!({"max_analyzer_offset": 7}), json!({"o": "two"}), Some("max_analyzer_offset has exceeded [6]"))]
fn the_longest_value(
    #[case] longest: u32,
    #[case] options: Value,
    #[case] source: Value,
    #[case] expected: Option<&str>,
) {
    let error = marked(Some(longest), &options, &source).err();

    let start = error
        .as_deref()
        .and_then(|error| error.split(" - maximum allowed").next());
    assert_eq!(start, expected);
}

#[rstest]
#[case::whole(json!(4), Ok(4))]
#[case::cut(json!(1.9), Ok(1))]
#[case::text(json!("4"), Ok(4))]
#[case::a_word(json!("x"), Err("failed to parse field [max_analyzer_offset]"))]
#[case::null(json!(null), Err("max_analyzer_offset doesn't support values of type: VALUE_NULL"))]
#[case::flag(json!(true), Err("max_analyzer_offset doesn't support values of type: VALUE_BOOLEAN"))]
#[case::list(json!([1]), Err("max_analyzer_offset doesn't support values of type: START_ARRAY"))]
fn how_far_is_a_whole_number(#[case] given: Value, #[case] expected: Result<i32, &str>) {
    let read = parsed(&json!({"max_analyzer_offset": given}));

    match (read, expected) {
        (Ok(read), Ok(last)) => assert_eq!(read.fields[0].last_start, Some(last)),
        (Err(err), Err(reason)) => assert!(err.reason.ends_with(reason), "{}", err.reason),
        (read, _) => panic!("{read:?}"),
    }
}

#[rstest]
#[case::nothing(0)]
#[case::below(-1)]
fn a_limit_below_one_is_refused(#[case] last: i32) {
    let highlight = parsed(&json!({"max_analyzer_offset": last})).unwrap();
    let error = positive(&highlight).unwrap_err().reason;
    assert_eq!(
        error,
        format!("the value [{last}] of max_analyzer_offset is invalid")
    );
    let highlight = parsed(&json!({"max_analyzer_offset": 1})).unwrap();
    assert_eq!(positive(&highlight), Ok(()));
}
