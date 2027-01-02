//! Which fields get the parts of a text. The errors are those of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::json;

use super::super::tests::{document, refusal, run};
use super::*;
use crate::ingest::{Pipeline, Stores};

#[rstest]
#[case::text(json!({"a": "b"}), json!({"a": "x.y"}), json!({"a": "x.y", "b": ["x.", "y"]}))]
#[case::texts(json!({"a": "b"}), json!({"a": ["x.y", "z"]}), json!({"a": ["x.y", "z"], "b": ["x.", "y", "z"]}))]
#[case::blank(json!({"a": "b"}), json!({"a": "  "}), json!({"a": "  ", "b": []}))]
#[case::missing(json!({"a": "b"}), json!({"x": 1}), json!({"x": 1, "b": []}))]
#[case::same_field(json!({"a": "a"}), json!({"a": "x.y"}), json!({"a": ["x.", "y"]}))]
#[case::object(json!({"a": {"b": "c"}}), json!({"a": {"b": "x.y"}}), json!({"a": {"b": "x.y", "c": ["x.", "y"]}}))]
#[case::objects(json!({"a": {"b": "c"}}), json!({"a": [{"b": "x.y"}, {"q": 1}]}), json!({"a": [{"b": "x.y", "c": ["x.", "y"]}, {"q": 1, "c": []}]}))]
#[case::text_for_object(json!({"a": {"b": "c"}}), json!({"a": "x"}), json!({"a": "x"}))]
fn the_parts_go_beside_the_text(
    #[case] map: Value,
    #[case] source: Value,
    #[case] expected: Value,
) {
    let options = json!({"field_map": map, "algorithm": {"delimiter": {"delimiter": "."}}});
    assert_eq!(
        run(&json!({"text_chunking": options}), &source).unwrap(),
        expected
    );
}

#[rstest]
#[case::missing(json!({"x": 1}))]
#[case::null(json!({"a": null}))]
fn a_missing_text_is_left_alone_when_told_so(#[case] source: Value) {
    let options = json!({"field_map": {"a": "b"}, "algorithm": {}, "ignore_missing": true});
    assert_eq!(
        run(&json!({"text_chunking": options}), &source).unwrap(),
        source
    );
}

/// The limit of a document counts all its texts, wherever they are.
#[test]
fn the_limit_leaves_a_part_for_each_text() {
    let options = json!({
        "field_map": {"o": {"b": "c"}, "l": "m", "a": "p"},
        "algorithm": {"delimiter": {"delimiter": ".", "max_chunk_limit": 6}},
    });
    let source =
        json!({"o": [{"b": "1.2.3.4"}, {"b": "1.2"}, {"b": ""}], "l": ["1.2", ""], "a": "1.2"});
    let cut = run(&json!({"text_chunking": options}), &source).unwrap();
    assert_eq!(cut["l"], json!(["1.2", ""]));
    let made = [&cut["o"][0]["c"], &cut["o"][1]["c"], &cut["m"], &cut["p"]];
    let count = made.iter().map(|parts| parts.as_array().unwrap().len());
    assert_eq!(count.clone().sum::<usize>(), 6, "{cut}");
    assert!(count.into_iter().all(|count| count > 0), "{cut}");
}

/// An index that takes only two words of a text.
struct Strict;

impl super::super::Target for Strict {
    fn stored(&self, _: &str, _: &str, _: Option<&str>) -> Option<Map<String, Value>> {
        None
    }

    fn by_number(&self, _: &str) -> Vec<String> {
        Vec::new()
    }

    fn max_tokens(&self, index: &str) -> usize {
        if index == "logs" { 2 } else { 100 }
    }
}

#[test]
fn the_index_says_how_many_words_a_text_may_have() {
    let pipeline =
        json!({"processors": [{"text_chunking": {"field_map": {"a": "b"}, "algorithm": {}}}]});
    let pipeline = Pipeline::parse("p", &pipeline, &Stores::default()).unwrap();
    let lookup = |_: &str| None;
    let run = |target: Option<&dyn super::super::Target>| {
        let mut env = Env {
            target,
            ..Env::new(&lookup)
        };
        pipeline
            .run("p", &mut document(&json!({"a": "x y z"})), &mut env)
            .err()
    };
    assert!(run(None).is_none());
    let refused = run(Some(&Strict)).expect("too many").reason;
    assert!(refused.contains("allowed maximum of [2]"), "{refused}");
}

#[rstest]
#[case::no_map(json!({"algorithm": {}}), "[field_map] required property is missing")]
#[case::no_algorithm(json!({"field_map": {"a": "b"}}), "[algorithm] required property is missing")]
#[case::ignore(json!({"field_map": {}, "algorithm": {}, "ignore_missing": "x"}), "[ignore_missing] property isn't a boolean, but of type [java.lang.String]")]
#[case::algorithm(json!({"field_map": {}, "algorithm": {"delimiter": 1}}), "java.lang.IllegalArgumentException: Unable to create text_chunking processor as parameters for [delimiter] algorithm must be an object")]
fn wrong_options_are_refused(#[case] options: Value, #[case] expected: &str) {
    assert_eq!(refusal(&json!({"text_chunking": options})), expected);
}
