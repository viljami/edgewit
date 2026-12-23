//! Char filters by name and from their settings; what they do is in the compat tests (`analysis_char_filters.rs`).

use rstest::rstest;
use serde_json::{Value, json};

use super::CharFilter;
use crate::analysis::params::Params;

fn define(settings: &Value) -> Result<Option<CharFilter>, String> {
    let kind = settings["type"].as_str().unwrap();
    CharFilter::define("it", kind, &Params::new(settings.as_object().unwrap()))
        .map_err(|error| error.reason)
}

#[test]
fn only_html_strip_has_a_name_of_its_own() {
    assert_eq!(
        CharFilter::named("html_strip"),
        Some(CharFilter::Html(Vec::new()))
    );
    assert_eq!(CharFilter::named("mapping"), None);
    assert!(CharFilter::needs_settings("mapping"));
}

#[rstest]
#[case::no_arrow(json!({"type": "mapping", "mappings": ["a=>b", "c"]}), "Line [2]: Invalid mapping rule : [c]")]
#[case::escape(json!({"type": "mapping", "mappings": ["a=>\\u00"]}), "Invalid escaped char in [\\u00]")]
#[case::file(json!({"type": "mapping", "mappings_path": "a.txt"}), "[mappings_path] is not supported by Edgewit: see the compatibility page")]
fn refused_mappings(#[case] settings: Value, #[case] reason: &str) {
    assert_eq!(define(&settings), Err(reason.to_owned()));
}
