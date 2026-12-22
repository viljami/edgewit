//! The analyzers against tokens OpenSearch 3.10.1's `_analyze` returned for the same text.

use rstest::rstest;

use super::{Analyzer, Token, language::Language};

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
    assert_eq!(texts(&Analyzer::Standard.analyze(text)), expected);
}

#[test]
fn standard_splits_words_over_255_chars() {
    let tokens = Analyzer::Standard.analyze(&"x".repeat(300));

    let lengths: Vec<usize> = tokens.iter().map(|token| token.text.len()).collect();
    assert_eq!(lengths, [255, 45]);
}

#[rstest]
#[case::simple(Analyzer::Simple, "Don't stop 3 times-Ⅷ", &["don", "t", "stop", "times"])]
#[case::whitespace(Analyzer::Whitespace, "Keep CASE\tand-punct.", &["Keep", "CASE", "and-punct."])]
#[case::keyword(Analyzer::Keyword, "One Whole Value", &["One Whole Value"])]
#[case::stop(Analyzer::Stop, "The fox AND the dog", &["fox", "dog"])]
#[case::english(Analyzer::Language(Language::English), "The dog's Running", &["dog", "run"])]
#[case::finnish(Analyzer::Language(Language::Finnish), "Taloissamme ja 2000", &["talo", "2000"])]
fn other_analyzers(#[case] analyzer: Analyzer, #[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(texts(&analyzer.analyze(text)), expected);
}

/// The filters that only one language has, and the words its stemmer treats alone.
#[rstest]
#[case::catalan_articles(Language::Catalan, "L'aigua d’homes d'una S'ESTIMA", &["aigu", "hom", "est"])]
#[case::dutch_given_stems(Language::Dutch, "Kind kinderen ei fiets fietsen", &["kinder", "kinder", "eier", "fiets", "fiets"])]
#[case::french_articles(Language::French, "L'homme qu’elle jusqu'aux chevaux", &["home", "cheval"])]
#[case::german_spellings(Language::German, "Häuser Haeuser Bauer Quelle Straße", &["haus", "haus", "bau", "quell", "strass"])]
#[case::arabic(Language::Arabic, "والكتاب مُدَرِّسُونَ ٢٠", &["كتاب", "مدرس", "20"])]
#[case::bengali(Language::Bengali, "বইগুলো ক্ষমা ১২", &["বই", "ক্সম", "12"])]
#[case::bulgarian(Language::Bulgarian, "градове жените", &["град", "жени"])]
#[case::czech(Language::Czech, "městech hradů", &["měst", "hrad"])]
#[case::hindi(Language::Hindi, "हिन्\u{200D}दी किताबें", &["हिंद", "किताब"])]
#[case::indonesian(Language::Indonesian, "membukukannya pelajar", &["buku", "ajar"])]
#[case::latvian(Language::Latvian, "tirgiem puķu", &["tirg", "puķ"])]
#[case::persian(Language::Persian, "کتاب\u{200C}ها می\u{200C}خوانم", &["كتاب", "خوانم"])]
#[case::sorani(Language::Sorani, "کتێبه\u{200C}کان پیاو", &["کتێب", "پیاو"])]
#[case::brazilian(Language::Brazilian, "traduções correram inglês", &["traduco", "corr", "ingles"])]
#[case::cjk(Language::Cjk, "東京都 the 本", &["東京", "京都", "本"])]
#[case::galician(Language::Galician, "camiños cantabamos traballadoras", &["camiñ", "cant", "traballad"])]
#[case::greek(Language::Greek, "Οι ΆΝΘΡΩΠΟΙ καθεστώτος φαγητά", &["ανθρωπ", "καθεστ", "φαγητ"])]
#[case::irish_prefixes(Language::Irish, "nAthair n-athair d'Éireann B’fhéidir t-uisce h-ard", &["athair", "athair", "éireann", "féidir", "uisce", "ard"])]
#[case::norwegian_ers(Language::Norwegian, "ders tvers kommers ers", &["der", "tver", "komm", "ers"])]
#[case::romanian_cedillas(Language::Romanian, "Şcoală școală ţară țară", &["școal", "școal", "țar", "țar"])]
#[case::turkish_letters(Language::Turkish, "IRMAK İzmir'de I\u{307}ZM\u{323}I\u{323}\u{307}R Ankara’nın", &["ırmak", "izmir", "izm\u{323}i\u{323}r", "ankar"])]
fn language_filters(#[case] language: Language, #[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(texts(&Analyzer::Language(language).analyze(text)), expected);
}

/// What `query_string` compares a pattern's letters with.
#[rstest]
#[case(Analyzer::Language(Language::Turkish), "IRM'A", "ırm'a")]
#[case(Analyzer::Language(Language::Irish), "d'nAth", "n-ath")]
#[case(Analyzer::Language(Language::Romanian), "\u{15e}co", "\u{219}co")]
#[case(Analyzer::Language(Language::English), "The's", "the's")]
#[case(Analyzer::Standard, "Ab", "ab")]
fn patterns_are_normalized(
    #[case] analyzer: Analyzer,
    #[case] pattern: &str,
    #[case] expected: &str,
) {
    assert_eq!(analyzer.normalize(pattern), expected);
}

#[test]
fn stop_words_leave_position_gaps() {
    let positions: Vec<u32> = Analyzer::Stop
        .analyze("the fox and a dog")
        .iter()
        .map(|token| token.position)
        .collect();

    assert_eq!(positions, [1, 4]);
}

#[rstest]
#[case("standard", Some(Analyzer::Standard))]
#[case("stop", Some(Analyzer::Stop))]
#[case("english", Some(Analyzer::Language(Language::English)))]
#[case("finnish", Some(Analyzer::Language(Language::Finnish)))]
#[case("thai", None)]
fn analyzers_by_name(#[case] name: &str, #[case] expected: Option<Analyzer>) {
    assert_eq!(Analyzer::named(name), expected);
    if let Some(analyzer) = expected {
        assert_eq!(analyzer.name(), name);
    }
}

#[test]
fn opensearch_only_names_are_not_edgewit_analyzers() {
    assert!(Analyzer::opensearch_only("thai"));
    assert!(Analyzer::named("thai").is_none());
    assert!(!Analyzer::opensearch_only("standard"));
    assert!(!Analyzer::opensearch_only("nope"));
}

#[test]
fn lists_of_stop_words_are_sorted() {
    assert!(super::stop_words::ALL.iter().all(|words| words.is_sorted()));
    assert!(super::filter::ENGLISH_STOP_WORDS.is_sorted());
}
