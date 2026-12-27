use rstest::rstest;
use serde_json::{Map, Value, json};

use super::*;
use crate::{error::ErrorKind, json_tree, mapping::Mappings, search::query};

fn highlight(text: &str) -> Result<Highlight, IndexError> {
    let node = json_tree::parse(&format!(r#"{{"highlight": {text}}}"#)).unwrap();
    parse(&node.fields().unwrap()[0])
}

mod offsets;
mod opensearch;

fn marked(highlight_body: &str, query_body: &str, source: &Value) -> Option<Value> {
    hit(highlight_body, query_body, source).remove("highlight")
}

/// What `highlight` adds to a hit.
fn hit(highlight_body: &str, query_body: &str, source: &Value) -> Map<String, Value> {
    let text = json!({"type": "text"});
    let mappings = Mappings::parse(&json!({"properties": {
        "message": text, "level": text, "m": text, "other": text, "tags": text, "n": {"type": "long"},
        "http": {"properties": {"msg": text}}, "host": {"type": "keyword"},
    }}))
    .unwrap();
    hit_in(&mappings, highlight_body, query_body, source)
}

fn hit_in(mappings: &Mappings, highlight: &str, query: &str, source: &Value) -> Map<String, Value> {
    let highlight = self::highlight(highlight).unwrap();
    let query = query::parse(&json_tree::parse(query).unwrap()).unwrap();
    let mut hit = Map::new();
    Marker::new(&highlight, &query, mappings)
        .mark((source, 0), &mut hit)
        .unwrap();
    hit
}

/// A value is shown as its field's normalizer writes it, and an empty one is not marked.
#[rstest]
#[case::normalized("n", json!("Foo Bar"), json!({"n": ["<em>foo bar</em>"]}))]
#[case::each_value("n", json!(["Foo Bar", "x", "FOO bar"]), json!({"n": ["<em>foo bar</em>", "<em>foo bar</em>"]}))]
#[case::plain_field("k", json!("foo bar"), json!({"k": ["<em>foo bar</em>"]}))]
#[case::plain_field_in_other_letters("k", json!("Foo Bar"), Value::Null)]
#[case::empty("n", json!(""), Value::Null)]
fn keyword_values_are_shown_normalized(
    #[case] field: &str,
    #[case] value: Value,
    #[case] expected: Value,
) {
    let mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "keyword", "normalizer": "lowercase"}, "k": {"type": "keyword"},
    }}))
    .unwrap();
    let highlight = highlight(r#"{"fields": {"*": {}}}"#).unwrap();
    let query = json!({"terms": {field: ["foo bar", ""]}}).to_string();
    let query = query::parse(&json_tree::parse(&query).unwrap()).unwrap();

    let mut hit = Map::new();
    let marker = Marker::new(&highlight, &query, &mappings);
    marker.mark((&json!({field: value}), 0), &mut hit).unwrap();

    assert_eq!(hit.remove("highlight").unwrap_or_default(), expected);
}

#[test]
fn defaults_are_em_tags_and_five_sentences_of_100() {
    let parsed = highlight(r#"{"fields": {"*": {}}}"#).unwrap();
    assert!(!parsed.html);
    assert_eq!(
        parsed.fields,
        [FieldOptions {
            pattern: "*".into(),
            pre_tag: "<em>".into(),
            post_tag: "</em>".into(),
            fragment_size: 100,
            number_of_fragments: 5,
            no_match_size: 0,
            require_field_match: true,
            by_score: false,
            scanner: Scanner::Sentence,
            highlighter: Highlighter::Unified,
            fragmenter: Fragmenter::Span,
            query: None,
            matched: Vec::new(),
            offsets: false,
            last_start: None,
        }]
    );
}

#[test]
fn field_settings_override_the_top_level_ones() {
    let parsed = highlight(
        r#"{"fragment_size": 20, "fields": [{"a": {"number_of_fragments": 0}}, {"b": {}}]}"#,
    )
    .unwrap();
    assert_eq!(parsed.fields[0].fragment_size, 20);
    assert_eq!(parsed.fields[0].number_of_fragments, 0);
    assert_eq!(parsed.fields[1].number_of_fragments, 5);
}

#[rstest]
#[case::top_level(
    r#"{"bogus": 1, "fields": {}}"#,
    ErrorKind::XContentParseException,
    "[highlight] unknown field [bogus]"
)]
#[case::in_a_field(
    r#"{"fields": {"a": {"bogus": 1}}}"#,
    ErrorKind::XContentParseException,
    "[highlight] failed to parse field [fields]"
)]
#[case::not_a_number(
    r#"{"fragment_size": "x", "fields": {}}"#,
    ErrorKind::XContentParseException,
    "[highlight] failed to parse field [fragment_size]"
)]
#[case::offsets_not_a_boolean(
    r#"{"offsets": 1, "fields": {}}"#,
    ErrorKind::XContentParseException,
    "[highlight] offsets doesn't support values of type: VALUE_NUMBER"
)]
#[case::pre_tags_alone(
    r#"{"pre_tags": ["<"], "fields": {}}"#,
    ErrorKind::ParsingException,
    "pre_tags are set but post_tags are not set"
)]
/// The reason without the `[line:col]` an `x_content_parse_exception` starts with (the compat tests check those).
fn bad_highlight_is_refused(#[case] body: &str, #[case] kind: ErrorKind, #[case] reason: &str) {
    let error = highlight(body).unwrap_err();
    let unpositioned = match error.reason.split_once("] ") {
        Some((position, rest)) if position.starts_with("[1:") => rest,
        _ => error.reason.as_str(),
    };
    assert_eq!((error.kind, unpositioned), (kind, reason));
}

#[test]
fn post_tags_alone_keep_the_default_pre_tag() {
    let parsed = highlight(r#"{"post_tags": [">"], "fields": {"m": {}}}"#).unwrap();
    let field = &parsed.fields[0];
    assert_eq!((&*field.pre_tag, &*field.post_tag), ("<em>", ">"));
}

#[test]
fn matched_words_are_wrapped_in_the_queried_field_only() {
    let source = json!({"message": "Slow request, slow disk", "level": "slow"});
    let out = marked(
        r#"{"fields": {"*": {}}}"#,
        r#"{"match": {"message": "slow"}}"#,
        &source,
    );
    assert_eq!(
        out,
        Some(json!({"message": ["<em>Slow</em> request, <em>slow</em> disk"]}))
    );
}

#[test]
fn without_require_field_match_every_field_is_marked() {
    let source = json!({"message": "slow request", "level": "slow"});
    let out = marked(
        r#"{"require_field_match": false, "fields": {"*": {}}}"#,
        r#"{"match": {"message": "slow"}}"#,
        &source,
    );
    assert_eq!(
        out,
        Some(json!({"level": ["<em>slow</em>"], "message": ["<em>slow</em> request"]}))
    );
}

#[test]
fn a_term_marks_a_whole_keyword_value() {
    let source = json!({"host": "web-01.example"});
    let out = marked(
        r#"{"pre_tags": "[", "post_tags": "]", "fields": {"host": {}}}"#,
        r#"{"term": {"host": "web-01.example"}}"#,
        &source,
    );
    assert_eq!(out, Some(json!({"host": ["[web-01.example]"]})));
}

#[rstest]
#[case::bool_must_not(r#"{"bool": {"must_not": [{"match": {"m": "disk"}}]}}"#)]
#[case::range(r#"{"range": {"n": {"gte": 1}}}"#)]
#[case::match_all(r#"{"match_all": {}}"#)]
fn queries_without_positive_terms_mark_nothing(#[case] query_body: &str) {
    let source = json!({"m": "disk full", "n": 3});
    assert_eq!(
        marked(r#"{"fields": {"*": {}}}"#, query_body, &source),
        None
    );
}

#[rstest]
#[case::query_string_pattern(r#"{"query_string": {"query": "m:sl*"}}"#)]
#[case::query_string_default_field(r#"{"query_string": {"query": "slow", "fields": ["m"]}}"#)]
#[case::prefix(r#"{"prefix": {"m": "sl"}}"#)]
#[case::wildcard(r#"{"wildcard": {"m": "s?ow"}}"#)]
#[case::phrase_prefix(r#"{"match_phrase_prefix": {"m": "slo"}}"#)]
#[case::nested_filter(
    r#"{"bool": {"filter": [{"constant_score": {"filter": {"match": {"m": "slow"}}}}]}}"#
)]
fn every_query_kind_marks_its_terms(#[case] query_body: &str) {
    let source = json!({"m": "slow disk", "other": "slow"});
    let out = marked(r#"{"fields": {"*": {}}}"#, query_body, &source);
    assert_eq!(out, Some(json!({"m": ["<em>slow</em> disk"]})));
}

/// Of two fragments that are as good, the later one is shown.
#[test]
fn long_values_are_cut_into_the_fragments_that_match() {
    let source = json!({"m": "alpha beta gamma delta epsilon zeta eta theta"});
    let out = marked(
        r#"{"fields": {"m": {"fragment_size": 12, "number_of_fragments": 1}}}"#,
        r#"{"match": {"m": "delta zeta"}}"#,
        &source,
    );
    assert_eq!(out, Some(json!({"m": ["epsilon <em>zeta</em>"]})));
}

#[test]
fn zero_fragments_returns_the_whole_value() {
    let source = json!({"m": "alpha beta gamma delta epsilon zeta eta theta"});
    let out = marked(
        r#"{"fields": {"m": {"fragment_size": 12, "number_of_fragments": 0}}}"#,
        r#"{"match": {"m": "theta"}}"#,
        &source,
    );
    assert_eq!(
        out,
        Some(json!({"m": ["alpha beta gamma delta epsilon zeta eta <em>theta</em>"]}))
    );
}

#[test]
fn html_encoder_escapes_the_value() {
    let source = json!({"m": "<b>slow</b> & co"});
    let out = marked(
        r#"{"encoder": "html", "fields": {"m": {}}}"#,
        r#"{"match": {"m": "slow"}}"#,
        &source,
    );
    assert_eq!(
        out,
        Some(json!({"m": ["&lt;b&gt;<em>slow</em>&lt;&#x2F;b&gt; &amp; co"]}))
    );
}

#[test]
fn array_values_and_nested_objects_are_marked_by_dotted_path() {
    let source = json!({"tags": ["slow", "fast"], "http": {"msg": "slow"}});
    let out = marked(
        r#"{"require_field_match": false, "fields": {"*": {}}}"#,
        r#"{"match": {"m": "slow"}}"#,
        &source,
    );
    assert_eq!(
        out,
        Some(json!({"http.msg": ["<em>slow</em>"], "tags": ["<em>slow</em>"]}))
    );
}

/// `long` has no words to mark, and its `text` has.
#[test]
fn a_multi_field_has_the_words_of_its_field() {
    let mappings = Mappings::parse(&json!({"properties": {
        "code": {"type": "long", "fields": {"text": {"type": "text"}}},
    }}))
    .unwrap();
    let fields = r#"{"fields": {"code*": {}}}"#;
    let query = r#"{"match": {"code.text": "20"}}"#;
    let hit = hit_in(&mappings, fields, query, &json!({"code": [10, 20]}));
    assert_eq!(hit["highlight"], json!({"code.text": ["<em>20</em>"]}));
}
