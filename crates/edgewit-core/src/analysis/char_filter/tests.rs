//! Char filters by name and from their settings; what they do is in the compat tests (`analysis_char_filters.rs`).

use rstest::rstest;
use serde_json::{Value, json};

use super::CharFilter;
use crate::analysis::{offsets::Filtered, params::Params};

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

/// What the `thai` analyzer changes before it looks for words, and what it leaves. The offsets of the tokens after it are
/// in the compat tests (`analyze_thai.rs`).
#[rstest]
#[case::zero_width("ก\u{200B}ข\u{200C}ค\u{200D}ง\u{FEFF}", "กขคง")]
#[case::doubled_mark("ก\u{E35}\u{E35} กก", "ก\u{E35} กก")]
#[case::two_e("เเก เก", "แก เก")]
#[case::am("ก\u{E4D}า ก\u{E4D}", "กำ ก\u{E4D}")]
#[case::am_around_a_tone("ก\u{E4D}\u{E49}า ก\u{E4D}ขา", "ก\u{E49}\u{E33} ก\u{E4D}ขา")]
#[case::tone_before_a_vowel_mark("ก\u{E48}\u{E34} ก\u{E48}น", "ก\u{E34}\u{E48} ก\u{E48}น")]
#[case::tone_between_equal_marks("ก\u{E34}\u{E48}\u{E34}", "ก\u{E34}\u{E48}")]
#[case::letter_before_a_vowel_mark("กน\u{E34}", "กน\u{E34}")]
#[case::long_vowel("ไทยๅ ฤๅ", "ไทยา ฤๅ")]
fn thai_spelling(#[case] text: &str, #[case] expected: &str) {
    let mut filtered = Filtered::new(text);

    CharFilter::Thai.apply(&mut filtered);

    assert_eq!(filtered.text, expected);
    assert!(!CharFilter::Thai.spends());
}

#[test]
fn a_spelling_that_stays_makes_no_edit() {
    assert!(super::thai::edits("แมวนอนอยู่บนเก้าอี้").is_empty());
    assert!(
        CharFilter::Pattern(
            crate::java_regex::JavaRegex::native("a").unwrap(),
            crate::java_regex::JavaRegex::native("a")
                .unwrap()
                .replacement("b")
                .unwrap()
        )
        .spends()
    );
}
