//! The analyzers against tokens OpenSearch 3.10.1's `_analyze` returned for the same text.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Analyzer, Token, params::Params};

fn named(name: &str) -> Analyzer {
    Analyzer::named(name).unwrap()
}

fn texts(tokens: &[Token]) -> Vec<&str> {
    tokens.iter().map(|token| token.text.as_str()).collect()
}

#[rstest]
#[case::words_lowercased("The QUICK brown fox", &["the", "quick", "brown", "fox"])]
#[case::apostrophes_and_acronyms("Dogs don't U.S.A. 3.14", &["dogs", "don't", "u.s.a", "3.14"])]
#[case::hyphens_and_email("e-mail foo@bar.com x_y", &["e", "mail", "foo", "bar.com", "x_y"])]
#[case::ideographs_alone("日本語のテキスト", &["日", "本", "語", "の", "テキスト"])]
#[case::southeast_asian_runs("ไทย ภาษา", &["ไทย", "ภาษา"])]
#[case::emoji_kept("ok 😀 👍🏽", &["ok", "😀", "👍🏽"])]
#[case::other_numbers_dropped("Ⅷ ① ２０２４", &["ⅷ", "２０２４"])]
#[case::dotted_i("İstanbul", &["istanbul"])]
#[case::punctuation_only("-- !! ..", &[])]
fn standard_splits_on_unicode_word_boundaries(#[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(texts(&named("standard").analyze(text)), expected);
}

#[test]
fn standard_splits_words_over_255_chars() {
    let tokens = named("standard").analyze(&"x".repeat(300));

    let lengths: Vec<usize> = tokens.iter().map(|token| token.text.len()).collect();
    assert_eq!(lengths, [255, 45]);
}

#[rstest]
#[case::simple(named("simple"), "Don't stop 3 times-Ⅷ", &["don", "t", "stop", "times"])]
#[case::whitespace(named("whitespace"), "Keep CASE\tand-punct.", &["Keep", "CASE", "and-punct."])]
#[case::keyword(named("keyword"), "One Whole Value", &["One Whole Value"])]
#[case::stop(named("stop"), "The fox AND the dog", &["fox", "dog"])]
#[case::english(named("english"), "The dog's Running", &["dog", "run"])]
#[case::finnish(named("finnish"), "Taloissamme ja 2000", &["talo", "2000"])]
fn other_analyzers(#[case] analyzer: Analyzer, #[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(texts(&analyzer.analyze(text)), expected);
}

/// The filters that only one language has, and the words its stemmer treats alone.
#[rstest]
#[case::catalan_articles("catalan", "L'aigua d’homes d'una S'ESTIMA", &["aigu", "hom", "est"])]
#[case::dutch_given_stems("dutch", "Kind kinderen ei fiets fietsen", &["kinder", "kinder", "eier", "fiets", "fiets"])]
#[case::french_articles("french", "L'homme qu’elle jusqu'aux chevaux", &["home", "cheval"])]
#[case::german_spellings("german", "Häuser Haeuser Bauer Quelle Straße", &["haus", "haus", "bau", "quell", "strass"])]
#[case::arabic("arabic", "والكتاب مُدَرِّسُونَ ٢٠", &["كتاب", "مدرس", "20"])]
#[case::bengali("bengali", "বইগুলো ক্ষমা ১২", &["বই", "ক্সম", "12"])]
#[case::bulgarian("bulgarian", "градове жените", &["град", "жени"])]
#[case::czech("czech", "městech hradů", &["měst", "hrad"])]
#[case::hindi("hindi", "हिन्\u{200D}दी किताबें", &["हिंद", "किताब"])]
#[case::indonesian("indonesian", "membukukannya pelajar", &["buku", "ajar"])]
#[case::latvian("latvian", "tirgiem puķu", &["tirg", "puķ"])]
#[case::persian("persian", "کتاب\u{200C}ها می\u{200C}خوانم", &["كتاب", "خوانم"])]
#[case::thai("thai", "ไท\u{200B}ย แมวนอนอยู่บนเก้าอี้ ๗ ABC เด็กๆ", &["ไทย", "แมว", "นอน", "บน", "เก้าอี้", "7", "abc", "เด็ก", "เด็ก"])]
#[case::sorani("sorani", "کتێبه\u{200C}کان پیاو", &["کتێب", "پیاو"])]
#[case::brazilian("brazilian", "traduções correram inglês", &["traduco", "corr", "ingles"])]
#[case::cjk("cjk", "東京都 the 本", &["東京", "京都", "本"])]
#[case::galician("galician", "camiños cantabamos traballadoras", &["camiñ", "cant", "traballad"])]
#[case::greek("greek", "Οι ΆΝΘΡΩΠΟΙ καθεστώτος φαγητά", &["ανθρωπ", "καθεστ", "φαγητ"])]
#[case::irish_prefixes("irish", "nAthair n-athair d'Éireann B’fhéidir t-uisce h-ard", &["athair", "athair", "éireann", "féidir", "uisce", "ard"])]
#[case::norwegian_ers("norwegian", "ders tvers kommers ers", &["der", "tver", "komm", "ers"])]
#[case::romanian_cedillas("romanian", "Şcoală școală ţară țară", &["școal", "școal", "țar", "țar"])]
#[case::turkish_letters("turkish", "IRMAK İzmir'de I\u{307}ZM\u{323}I\u{323}\u{307}R Ankara’nın", &["ırmak", "izmir", "izm\u{323}i\u{323}r", "ankar"])]
fn language_filters(#[case] language: &str, #[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(texts(&named(language).analyze(text)), expected);
}

/// What `query_string` compares a pattern's letters with.
#[rstest]
#[case(named("turkish"), "IRM'A", "ırm'a")]
#[case(named("irish"), "d'nAth", "n-ath")]
#[case(named("romanian"), "\u{15e}co", "\u{219}co")]
#[case(named("english"), "The's", "the's")]
#[case(named("standard"), "Ab", "ab")]
fn patterns_are_normalized(
    #[case] analyzer: Analyzer,
    #[case] pattern: &str,
    #[case] expected: &str,
) {
    assert_eq!(analyzer.normalize(pattern), expected);
}

#[test]
fn stop_words_leave_position_gaps() {
    let positions: Vec<u32> = named("stop")
        .analyze("the fox and a dog")
        .iter()
        .map(|token| token.position)
        .collect();

    assert_eq!(positions, [1, 4]);
}

#[rstest]
#[case("standard")]
#[case("stop")]
#[case("english")]
#[case("finnish")]
#[case("snowball")]
fn analyzers_by_name(#[case] name: &str) {
    assert_eq!(named(name).name(), name);
}

#[rstest]
#[case("nope")]
fn names_without_an_analyzer(#[case] name: &str) {
    assert!(Analyzer::named(name).is_none());
}

#[test]
fn lists_of_stop_words_are_sorted() {
    assert!(super::stop_words::ALL.iter().all(|words| words.is_sorted()));
    assert!(super::filter::ENGLISH_STOP_WORDS.is_sorted());
}

/// `snowball` with its settings. The words are those of the compat tests (`analysis_scanners.rs`).
#[rstest]
#[case::default(json!({}), "The runner's HOUSES", &["runner", "hous"])]
#[case::stop_words(json!({"stopwords": ["runner"]}), "The runner's HOUSES", &["the", "hous"])]
#[case::porter(json!({"language": "Porter"}), "The runner's", &["the", "runner"])]
#[case::no_possessive(json!({"language": "Swedish"}), "the runner's", &["the", "runner's"])]
#[case::dutch(json!({"language": "Dutch"}), "De huizen", &["huiz"])]
#[case::german(json!({"language": "German"}), "Die Häuser", &["haus"])]
#[case::german2(json!({"language": "German2"}), "Die Haeuser", &["haus"])]
#[case::french(json!({"name": "French"}), "Les maisons", &["maison"])]
#[case::turkish(json!({"language": "Turkish"}), "ISPARTA", &["ıspar"])]
fn snowball(#[case] settings: Value, #[case] text: &str, #[case] expected: &[&str]) {
    let params = Params::new(settings.as_object().unwrap());
    let analyzer = super::builtin::define("it", "snowball", &params)
        .unwrap()
        .unwrap();
    assert_eq!(texts(&analyzer.analyze(text)), expected);
}
