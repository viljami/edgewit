use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::Value;

use super::Dictionary;

fn read(affixes: &str, words: &str) -> Dictionary {
    let words = [words.as_bytes().to_vec()];
    Dictionary::read(affixes.as_bytes(), &words, false).expect("a dictionary")
}

fn stems(affixes: &str, words: &str, word: &str) -> Vec<String> {
    read(affixes, words).stems(word, true)
}

/// Small dictionaries, 60 of them made up at random, with what OpenSearch 3.10.1 makes of words with them: a word that is
/// not in the dictionary stays as it is.
#[test]
fn stems_are_those_of_opensearch() {
    let recorded: Vec<Value> =
        serde_json::from_str(include_str!("tests/recorded.json")).expect("JSON");
    assert_eq!(recorded.len(), 90);
    for case in recorded {
        let text = |name: &str| case[name].as_str().expect("a text").as_bytes().to_vec();
        let ignore_case = case["ignore_case"] == true;
        let dictionary = Dictionary::read(&text("affixes"), &[text("words")], ignore_case);
        let dictionary = dictionary.expect("a dictionary");
        let expected: BTreeMap<String, Vec<String>> =
            serde_json::from_value(case["stems"].clone()).expect("stems");
        for (word, expected) in expected {
            let mut found = dictionary.stems(&word, true);
            if found.is_empty() {
                found.push(word.clone());
            }
            assert_eq!(found, expected, "{word} in {}", case["name"]);
        }
    }
}

/// Lucene writes the first stem over the word before it reads the others that lie in it: `oktat`, `oktatatás`.
#[test]
fn a_stem_does_not_change_the_next() {
    let affixes = "PFX A Y 1\nPFX A 0 ki .\nSFX B Y 2\nSFX B 0 ást .\nSFX B 0 t .\n";
    let words = "2\noktat/AB\nkioktatás/B\n";
    let affixes = format!("SET UTF-8\n{affixes}");
    assert_eq!(stems(&affixes, words, "kioktatást"), ["oktat", "kioktatás"]);
}

#[test]
fn a_stem_comes_as_often_as_it_is_found() {
    let affixes = "SFX A Y 1\nSFX A 0 s .\nSFX B Y 1\nSFX B 0 s .\n";
    let dictionary = read(affixes, "1\ncat/AB\n");
    assert_eq!(dictionary.stems("cats", false), ["cat", "cat"]);
    assert_eq!(dictionary.stems("cats", true), ["cat"]);
}

/// OpenSearch's node ends with a stack overflow.
#[test]
fn a_prefix_that_leaves_a_word_as_long_as_it_was_ends() {
    let affixes = "COMPLEXPREFIXES\nPFX A Y 1\nPFX A a b/A .\n";
    assert_eq!(stems(affixes, "1\na/A\n", "b"), Vec::<String>::new());
    let affixes = "COMPLEXPREFIXES\nPFX A Y 3\nPFX A a y/A .\nPFX A b a/A .\nPFX A a b/A .\n";
    let found = read(affixes, "1\nac/A\n").stems("yc", false);
    assert_eq!(found, ["ac", "ac", "ac"]);
}

#[rstest]
#[case::latin_2("SET ISO8859-2", b"1\n\xB1/A\n", "ąs", "ą")]
#[case::windows("SET microsoft-cp1251", b"1\n\xE4/A\n", "дs", "д")]
#[case::latin_1_by_default("", b"1\n\xE4/A\n", "äs", "ä")]
#[case::thai("SET TIS620-2533", b"1\n\xA1/A\n", "กs", "ก")]
#[case::utf_8_with_a_mark("\u{FEFF}SET UTF-8", "1\nд/A\n".as_bytes(), "дs", "д")]
fn encodings(#[case] first: &str, #[case] words: &[u8], #[case] word: &str, #[case] stem: &str) {
    let affixes = format!("{first}\nSFX A Y 1\nSFX A 0 s .\n");
    let dictionary = Dictionary::read(affixes.as_bytes(), &[words.to_vec()], false);
    assert_eq!(dictionary.expect("a dictionary").stems(word, true), [stem]);
}

#[test]
fn words_come_from_every_file() {
    let lists = [b"1\none\n".to_vec(), b"1\ntwo\n".to_vec()];
    let dictionary = Dictionary::read(b"", &lists, false).expect("a dictionary");
    assert_eq!(dictionary.stems("one", true), ["one"]);
    assert_eq!(dictionary.stems("two", true), ["two"]);
    let empty = Dictionary::read(b"", &[], false).expect("a dictionary");
    assert_eq!(empty.stems("one", true), Vec::<String>::new());
    assert_eq!(empty.stems("", true), Vec::<String>::new());
}

#[rstest]
#[case("", "1\nabcd\n", 12)]
#[case("", "1\nab st:abcdef\n", 18)]
#[case("OCONV 1\nOCONV a bcd\n", "1\nab\n", 18)]
fn the_longest_stem(#[case] affixes: &str, #[case] words: &str, #[case] bytes: usize) {
    assert_eq!(read(affixes, words).longest_stem(), bytes);
}

#[rstest]
#[case::encoding("SET nonsense\n", "Unknown encoding: nonsense")]
#[case::flags("FLAG weird\n", "Unknown flag type: weird")]
#[case::too_few_rules("SFX A Y 2\nSFX A 0 s .\n", "The file ends before its last rule")]
#[case::short_rule("SFX A Y 1\nSFX A 0\n", "Invalid syntax: SFX A 0")]
#[case::count("SFX A Y x\n", "Affix rule header expected; got SFX A Y x")]
#[case::header("SFX A Y\n", "Invalid syntax: SFX A Y")]
#[case::other_flag(
    "SFX A Y 1\nSFX B 0 s\n",
    "Affix rule mismatch. Header: SFX A Y 1; rule: SFX B 0 s"
)]
#[case::number("REP x\n", "For input string: \"x\"")]
#[case::number_of_map("MAP x\n", "For input string: \"x\"")]
#[case::number_of_break("BREAK x\n", "For input string: \"x\"")]
#[case::number_of_patterns("CHECKCOMPOUNDPATTERN x\n", "For input string: \"x\"")]
#[case::more_than_a_break("BREAK 1\nBREAK - x\n", "Invalid syntax: BREAK - x")]
#[case::large_flag(
    "FLAG num\nSFX 65510 Y 1\nSFX 65510 0 s\n",
    "Num flags should be between 0 and 65510, found 65510"
)]
#[case::flag("FLAG\n", "Illegal FLAG specification: FLAG")]
#[case::twice(
    "ICONV 2\nICONV a b\nICONV a c\n",
    "duplicate mapping specified for: a"
)]
fn affix_files_that_cannot_be_read(#[case] affixes: &str, #[case] reason: &str) {
    let error = Dictionary::read(affixes.as_bytes(), &[], false).unwrap_err();
    assert_eq!(error.to_string(), reason);
}

/// The encoding and the style of flags are looked for in the first 30,719 bytes.
#[rstest]
#[case::before(30_719, None)]
#[case::cut_short(30_720, Some("Unknown encoding: UTF-"))]
#[case::after(
    30_727,
    Some(
        "SET directive should occur at most once, and in the first 30720 bytes of the *.aff file"
    )
)]
fn how_far_an_encoding_is_looked_for(#[case] end: usize, #[case] refused: Option<&str>) {
    let set = "SET UTF-8";
    let affixes = format!("#{}\n{set}\n", "x".repeat(end - set.len() - 2));
    let words = ["1\nд\n".as_bytes().to_vec()];
    let read = Dictionary::read(affixes.as_bytes(), &words, false);
    let error = read.as_ref().err().map(ToString::to_string);
    assert_eq!(error.as_deref(), refused);
    if let Ok(dictionary) = read {
        assert_eq!(dictionary.stems("д", true), ["д"]);
    }
}

#[rstest]
#[case::alias("AF 1\nAF A\n", "1\ncat/2\n", "Bad flag alias number:2")]
#[case::alias_zero("AF 1\nAF A\n", "1\ncat/0\n", "Bad flag alias number:0")]
#[case::description("AM 1\nAM st:a\n", "1\ncat\t5\n", "Bad flag alias number:5")]
fn words_that_cannot_be_read(#[case] affixes: &str, #[case] words: &str, #[case] reason: &str) {
    let words = [words.as_bytes().to_vec()];
    let error = Dictionary::read(affixes.as_bytes(), &words, false).unwrap_err();
    assert_eq!(error.to_string(), reason);
}
