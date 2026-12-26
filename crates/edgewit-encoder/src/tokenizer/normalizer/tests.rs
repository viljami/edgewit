//! The steps before a text is cut.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn steps(json: Value) -> Result<Vec<Normalizer>, Error> {
    let written: Written = serde_json::from_value(json).unwrap();
    let mut steps = Vec::new();
    written.read(&mut steps)?;
    Ok(steps)
}

fn bert(clean: bool, ideographs: bool, accents: Option<bool>, lowercase: bool) -> Value {
    json!({
        "type": "BertNormalizer", "clean_text": clean, "handle_chinese_chars": ideographs, "strip_accents": accents,
        "lowercase": lowercase
    })
}

#[rstest]
#[case::nothing(bert(false, false, None, false), "É\u{0}京\t", "É\u{0}京\t")]
#[case::clean(
    bert(true, false, None, false),
    "É\u{0}\u{200b}\u{fffd}京\t\u{2003}x\r\n",
    "É京  x  "
)]
#[case::ideographs(bert(false, true, None, false), "a京b", "a 京 b")]
#[case::lowercase(bert(false, false, None, true), "ÉA", "ea")]
#[case::keeps_accents(bert(false, false, Some(false), true), "ÉA", "éa")]
#[case::accents_only(bert(false, false, Some(true), false), "ÉA", "EA")]
#[case::lower(json!({"type": "Lowercase"}), "ÉİA", "éi\u{307}a")]
#[case::without_marks(json!({"type": "StripAccents"}), "e\u{301}\u{93f}é", "eé")]
#[case::nfc(json!({"type": "NFC"}), "e\u{301}ﬁ", "éﬁ")]
#[case::nfd(json!({"type": "NFD"}), "éﬁ", "e\u{301}ﬁ")]
#[case::nfkc(json!({"type": "NFKC"}), "e\u{301}ﬁ", "éfi")]
#[case::nfkd(json!({"type": "NFKD"}), "éﬁ", "e\u{301}fi")]
#[case::left(json!({"type": "Strip", "strip_left": true, "strip_right": false}), " a ", "a ")]
#[case::right(json!({"type": "Strip", "strip_left": false, "strip_right": true}), " a ", " a")]
#[case::replace(json!({"type": "Replace", "pattern": {"String": "."}, "content": "$0"}), "a.b", "a$0b")]
#[case::pattern(json!({"type": "Replace", "pattern": {"Regex": " {2,}"}, "content": " "}), "a   b c", "a b c")]
#[case::several(
    json!({"type": "Sequence", "normalizers": [{"type": "NFD"}, {"type": "StripAccents"}, {"type": "Lowercase"}]}),
    "É",
    "e"
)]
fn a_step_changes_the_text(#[case] json: Value, #[case] text: &str, #[case] expected: &str) {
    let normal = steps(json)
        .unwrap()
        .iter()
        .fold(text.to_owned(), |text, step| step.apply(&text));
    assert_eq!(normal, expected);
}

#[rstest]
#[case::pattern(json!({"type": "Replace", "pattern": {"Regex": "("}, "content": ""}), "a pattern cannot be read: ")]
#[case::table(json!({"type": "Precompiled", "precompiled_charsmap": "AA"}), "[precompiled_charsmap] is damaged")]
fn a_damaged_step_is_refused(#[case] json: Value, #[case] reason: &str) {
    let refused = steps(json).unwrap_err().to_string();
    let expected = format!("The tokenizer cannot be used: {reason}");
    assert!(refused.starts_with(&expected), "{refused}");
}
