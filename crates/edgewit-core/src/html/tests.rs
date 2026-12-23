//! HTML against what OpenSearch 3.10.1's `html_strip` leaves of it.

use rstest::rstest;

use super::edits;
use crate::analysis::offsets::Filtered;

fn stripped(text: &str, kept: &[String]) -> String {
    let mut filtered = Filtered::new(text);
    filtered.edit(&edits(text, kept));
    filtered.text
}

#[rstest]
#[case::inline_tags("<b>a</b>c", &[], "ac")]
#[case::blocks_are_lines("<p>a</p>b", &[], "\na\nb")]
#[case::kept("<p>a<b>c</b></p>", &["b"], "\na<b>c</b>\n")]
#[case::named("&eacute;&lt;&nbsp;x", &[], "é< x")]
#[case::without_semicolon("&eacute x &amp y", &[], "&eacute x &amp y")]
#[case::numbers("&#65;&#x42;&#66 c", &[], "AB&#66 c")]
#[case::unknown("&nope; &;", &[], "&nope; &;")]
#[case::comment("a<!-- <b> -->c", &[], "ac")]
#[case::open_comment("a<!-- b", &[], "a")]
#[case::processing("a<?xml b?>c", &[], "ac")]
#[case::open_processing("a<?xml b", &[], "a<?xml b")]
#[case::doctype("<!DOCTYPE html>a", &[], "a")]
#[case::cdata("<![CDATA[a<b]]>", &[], "a<b")]
#[case::script("<script>a</script>b", &[], "\nb")]
#[case::script_with_attributes("<SCRIPT type='x'>a</SCRIPT >b", &[], "\nb")]
#[case::open_script("a<script>b", &[], "a")]
#[case::style("<style>a</style>b", &[], "\nb")]
#[case::bracket("a < b > c", &[], "a  c")]
#[case::quoted_bracket("<a b='>'>c", &[], "c")]
#[case::bare_quote("<a '>c'>", &[], "c'>")]
#[case::not_closed("a<b", &[], "a")]
#[case::closing_with_space("a</b >c", &[], "ac")]
#[case::umlaut_tag("a<ä>b", &[], "a\nb")]
#[case::too_large("&#x110000;a", &[], "&#x110000;a")]
fn html(#[case] text: &str, #[case] kept: &[&str], #[case] expected: &str) {
    let kept: Vec<String> = kept.iter().map(|&tag| tag.to_owned()).collect();

    assert_eq!(stripped(text, &kept), expected);
}

#[test]
fn many_open_brackets_are_read_once() {
    let text = "<a b='".repeat(100_000);

    assert_eq!(stripped(&text, &[]).len(), text.len());
}
