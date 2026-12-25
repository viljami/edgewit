//! `hyphenation_decompounder`, with OpenSearch 3.10.1's answers.

use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use rstest::rstest;
use serde_json::{Value, json};

use super::{after, define};
use crate::analysis::{
    chain::{Chain, Component},
    definitions::Definitions,
    dictionaries::tests::folder,
    differences::Differences,
    registry::Analyzers,
    tokenizer::Tokenizer,
};

/// The parts of each word of `text` with the patterns of a file.
fn parts(file: &[u8], mut settings: Value, text: &str) -> Result<String, String> {
    static FILES: AtomicUsize = AtomicUsize::new(0);
    let name = format!("hyphenated-{}.xml", FILES.fetch_add(1, Relaxed));
    fs::write(folder().path().join(&name), file).unwrap();
    settings["type"] = json!("hyphenation_decompounder");
    settings["hyphenation_patterns_path"] = json!(name);
    let filter = define(&settings).map_err(|error| error.into_error().reason)?;
    let words = after(filter.unwrap(), text).into_iter();
    Ok(words.map(|(word, _)| word).collect::<Vec<_>>().join(" "))
}

/// Patterns and words made up at random.
#[test]
fn parts_are_those_of_opensearch() {
    let recorded: Vec<Value> = serde_json::from_str(include_str!("hyphenated.json")).unwrap();
    assert_eq!(recorded.len(), 40);
    for case in &recorded {
        let patterns = case["patterns"].as_str().unwrap();
        for run in case["runs"].as_array().unwrap() {
            let mut settings = run["settings"].clone();
            settings["word_list"] = case["list"].clone();
            for (word, expected) in run["words"].as_object().unwrap() {
                let expected = expected.as_array().unwrap().iter();
                let expected = std::iter::once(word.as_str())
                    .chain(expected.map(|part| part.as_str().unwrap()))
                    .collect::<Vec<_>>()
                    .join(" ");
                let found = parts(patterns.as_bytes(), settings.clone(), word);
                assert_eq!(found, Ok(expected), "{settings} {patterns}");
            }
        }
    }
}

const CLASSES: &str = "<classes>aA bB eE lL tTäÄ</classes>";
const ALL: Option<&str> =
    Some("tabell ta bell Tabelle bell tabe ta be betten be tälle bäll abab (tabell be");
/// Without `e1t`.
const FEWER: Option<&str> =
    Some("tabell ta bell Tabelle bell tabe ta be betten tälle bäll abab (tabell be");
const NONE: Option<&str> = Some("tabell Tabelle tabe betten tälle bäll abab (tabell");

/// Files as people have them; a part of one letter less, such as `tabel`, is not in the list.
#[rstest]
#[case::plain("<h>C<patterns>a1b e1t</patterns></h>", ALL)]
#[case::doctype(
    "<!DOCTYPE hyphenation-info SYSTEM \"hyphenation.dtd\">\n<h>C<patterns>a1b e1t</patterns></h>",
    ALL
)]
#[case::doctype_elsewhere(
    "<!DOCTYPE h PUBLIC \"x\" \"http://a.b/HYPHENATION.dtd\"><h>C<patterns>a1b e1t</patterns></h>",
    ALL
)]
#[case::doctype_by_name(
    "<!DOCTYPE h PUBLIC \"hyphenation-info\" \"x.dtd\"><h>C<patterns>a1b e1t</patterns></h>",
    ALL
)]
#[case::another_doctype(
    "<!DOCTYPE h SYSTEM \"other.dtd\"><h>C<patterns>a1b e1t</patterns></h>",
    None
)]
#[case::another_doctype_later(
    "<?xml version=\"1.0\"?>\n<!-- a --> <!DOCTYPE h SYSTEM \"other.dtd\"><h>C<patterns>a1b e1t</patterns></h>",
    None
)]
#[case::doctype_in_a_comment(
    "<!-- <!DOCTYPE h SYSTEM 'a'> --><h>C<patterns>a1b e1t</patterns></h>",
    ALL
)]
#[case::entity(
    "<!DOCTYPE h [<!ENTITY x \"a1b\">]><h>C<patterns>&x; e1t</patterns></h>",
    ALL
)]
#[case::entity_in_a_file(
    "<!DOCTYPE h [<!ENTITY x SYSTEM \"/etc/passwd\">]><h>C<patterns>&x; e1t</patterns></h>",
    None
)]
#[case::namespace(
    "<x:h xmlns:x=\"u\"><x:classes>aA bB eE lL tTäÄ</x:classes><x:patterns>a1b</x:patterns></x:h>",
    FEWER
)]
#[case::text_as_it_is("<h>C<patterns><![CDATA[a1b]]> e1t</patterns></h>", ALL)]
#[case::pattern_in_two_pieces("<h>C<patterns>a<?x y?>1b</patterns></h>", FEWER)]
#[case::a_later_pattern_counts("<h>C<patterns>a1b a2b</patterns></h>", NONE)]
#[case::no_letters("<h><patterns>a1b e1t</patterns></h>", NONE)]
#[case::no_patterns("<h>C</h>", NONE)]
#[case::two_counts(
    "<h>C<patterns>12a3b e45t 7 1</patterns></h>",
    Some("tabell tab Tabelle tabe tab betten tälle bäll abab (tabell")
)]
#[case::unknown_encoding(
    "<?xml version=\"1.0\" encoding=\"nope\"?><h>C<patterns>a1b e1t</patterns></h>",
    None
)]
#[case::not_closed("<h>C<patterns>a1b", None)]
#[case::no_xml("a1b", None)]
fn files(#[case] file: &str, #[case] expected: Option<&str>) {
    let file = file.replace("<h>C", &format!("<h>{CLASSES}"));
    check(file.as_bytes(), expected);
}

/// The letter `á` in one byte, with the encoding named and not.
#[rstest]
#[case::named("<?xml version='1.0' encoding = 'iso-8859-1' ?>", FEWER)]
#[case::not_named("", None)]
fn files_in_other_encodings(#[case] start: &str, #[case] expected: Option<&str>) {
    let file = format!(
        "{start}<h><classes>aA bB eE lL tT\u{e4}\u{c4}</classes><patterns>a1b \u{e1}1l</patterns></h>"
    );
    let bytes: Vec<u8> = file
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap())
        .collect();
    check(&bytes, expected);
}

fn check(file: &[u8], expected: Option<&str>) {
    let list = ["ta", "bell", "tab", "le", "ä", "ll", "et", "be", "te"];
    let settings = json!({"word_list": list, "min_word_size": 2, "min_subword_size": 1});
    let text = "tabell Tabelle tabe betten tälle bäll abab (tabell";
    let expected = expected.ok_or("Exception while reading hyphenation_patterns_path.");
    let expected = expected.map(str::to_owned).map_err(str::to_owned);
    assert_eq!(parts(file, settings, text), expected);
}

/// Words that a file cuts itself, whatever its patterns say.
#[rstest]
#[case::words("ta-bell-ta tabe-ll", CUT)]
#[case::another_hyphen("<hyphen-char value=\"=\"/>ta=bell=ta", CUT)]
#[case::hyphen_of_two_letters("<hyphen-char value=\"==\"/>ta=bell=ta", "tabellta tab")]
#[case::elements("ta<hyphen/>bell<hyphen/>ta", CUT)]
#[case::letters_without_a_hyphen(
    "ta<hyphen no=\"be\"/>ll<hyphen/>ta",
    "tabellta tabell tab ta bell be ll ta"
)]
#[case::element_first("<hyphen no=\"ta\"/>bell<hyphen/>ta", "tabellta tabell tab ll ta")]
fn exceptions(#[case] given: &str, #[case] expected: &str) {
    let (char, words) = given.split_at(given.find("/>ta=").map_or(0, |at| at + 2));
    let file = format!(
        "<h>{char}<classes>aA bB eE lL tT</classes><exceptions>{words}</exceptions>\
         <patterns>b1e</patterns></h>"
    );
    let list = [
        "ta", "bell", "tab", "ell", "be", "ll", "tabell", "a", "bel", "tabel",
    ];
    let settings = json!({"word_list": list, "min_word_size": 4});
    let found = parts(file.as_bytes(), settings, "tabellta");
    assert_eq!(found, Ok(expected.to_owned()));
}

const CUT: &str = "tabellta tabell ta bell ta";

/// A letter of two UTF-16 units, and words that are in the list themselves.
#[rstest]
#[case::long_letter("a1𐐨b2e b1𐐨1l", json!({}), "ta𐐨bell tab𐐨ll", "ta𐐨bell tab𐐨ll")]
#[case::longest("a1b l1t", json!({"only_longest_match": true}), "tabellta tabelltat", "tabellta tabelltat")]
#[case::no_inner("a1b l1t", json!({"no_sub_matches": true}), "tabellta tabelltab", "tabellta tabelltab")]
fn whole_words(
    #[case] patterns: &str,
    #[case] mut settings: Value,
    #[case] text: &str,
    #[case] expected: &str,
) {
    let file =
        format!("<h><classes>aA bB eE lL tT 𐐨𐐀</classes><patterns>{patterns}</patterns></h>");
    settings["word_list"] = json!([
        "ta", "bell", "𐐨be", "𐐨bell", "be", "ll", "𐐨", "b", "l", "tabellta"
    ]);
    settings["min_word_size"] = json!(2);
    settings["min_subword_size"] = json!(1);
    let found = parts(file.as_bytes(), settings, text);
    assert_eq!(found, Ok(expected.to_owned()));
}

/// A long text without spaces has as many places as letters: each looks only at the near ones.
#[test]
fn a_long_word() {
    let file = "<h><classes>a</classes><patterns>1a</patterns></h>";
    fs::write(folder().path().join("long.xml"), file).unwrap();
    let filter = define(&json!({
        "type": "hyphenation_decompounder", "hyphenation_patterns_path": "long.xml",
        "word_list": ["aa"], "max_subword_size": 1_000_000_000,
    }));
    let chain = Chain {
        char_filters: Vec::new(),
        tokenizer: Component::new("keyword", Tokenizer::Keyword),
        filters: vec![Component::new("it", filter.unwrap().unwrap())],
    };
    let tokens = chain.run(&"a".repeat(200_000)).list;
    // Two for each place: `aa`, and `aaa` without its last letter.
    assert_eq!(tokens.len(), 1 + (200_000 - 1) + (200_000 - 2));
}

/// An index that exists keeps its analyzer without the file.
#[test]
fn a_file_that_is_gone() {
    let mut definitions = Definitions::default();
    definitions.set("filter.f.type", &json!("hyphenation_decompounder"));
    definitions.set("filter.f.word_list", &json!(["a"]));
    definitions.set("filter.f.hyphenation_patterns_path", &json!("gone.xml"));
    let limits = Differences::default();
    let stored = Analyzers::rebuild(&definitions, limits, Differences::ANY).unwrap();
    let cause = stored.check_files().unwrap_err().detail.unwrap().caused_by;
    assert_eq!(
        cause.unwrap().reason,
        "Exception while reading hyphenation_patterns_path."
    );
}
