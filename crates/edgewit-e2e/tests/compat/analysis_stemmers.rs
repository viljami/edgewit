//! The languages of the `stemmer` and `snowball` token filters, as OpenSearch 3.10.1 stems them.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/stemmer/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::call::{call, ok};

/// The words of `text` after the token filter `kind` of `language`, with spaces between them.
async fn stemmed(kind: &str, language: &str, text: &str) -> String {
    let filter = json!({"type": kind, "language": language});
    let body = json!({"tokenizer": "whitespace", "filter": [filter], "text": text});
    let answer = ok("POST", "/_analyze", Some(&body.to_string())).await;
    let tokens = answer["tokens"].as_array().unwrap();
    let stems: Vec<&str> = tokens
        .iter()
        .map(|token| token["token"].as_str().unwrap())
        .collect();
    stems.join(" ")
}

#[rstest]
#[case::arabic("arabic", "والكتاب مدرسون", "كتاب مدرس")]
#[case::armenian("armenian", "գրքերի", "գրքերի")]
#[case::basque("basque", "etxeetan", "etxe")]
#[case::bengali("bengali", "বইগুলো", "বই")]
#[case::brazilian("brazilian", "traduções correram", "traduco corr")]
#[case::bulgarian("bulgarian", "градове жените", "град жени")]
#[case::catalan("catalan", "gossos", "goss")]
#[case::czech("czech", "městech hradů", "měst hrad")]
#[case::danish("danish", "hundene", "hund")]
#[case::dutch("dutch", "huizen fietsen", "huiz fiets")]
#[case::english("english", "jumping foxes happily", "jump fox happili")]
#[case::possessive_english("possessive_english", "dog's cats", "dog cats")]
#[case::porter2("porter2", "generously", "generous")]
#[case::porter("porter", "generously", "gener")]
#[case::estonian("estonian", "raamatutes", "raama")]
#[case::finnish("finnish", "taloissamme", "talo")]
#[case::french("french", "chevaux continuellement", "cheval continuel")]
#[case::light_french("light_french", "chevaux continuellement", "cheval continuel")]
#[case::galician("galician", "camiños", "camiñ")]
#[case::german("german", "Häuser häuser", "Haus haus")]
#[case::light_german("light_german", "häusern", "haus")]
#[case::greek("greek", "ανθρωποι", "ανθρωπ")]
#[case::hindi("hindi", "किताबें", "किताब")]
#[case::hungarian("hungarian", "házakban", "ház")]
#[case::indonesian("indonesian", "membukukannya", "buku")]
#[case::irish("irish", "leabharlanna", "leabharlanna")]
#[case::italian("italian", "cavalli", "cavall")]
#[case::light_italian("light_italian", "cavalli", "cavall")]
#[case::latvian("latvian", "tirgiem", "tirg")]
#[case::lithuanian("lithuanian", "knygomis", "knyg")]
#[case::norwegian("norwegian", "hundene", "hund")]
#[case::romanian("romanian", "copiilor", "cop")]
#[case::russian("russian", "книгами", "книг")]
#[case::sorani("sorani", "کتێبەکان", "کتێب")]
#[case::spanish("spanish", "caballos", "caball")]
#[case::light_spanish("light_spanish", "caballos", "caball")]
#[case::swedish("swedish", "hundarna", "hund")]
#[case::turkish("turkish", "kitaplar", "kitap")]
#[case::portuguese("portuguese", "cavalos", "caval")]
#[case::light_portuguese("light_portuguese", "cavalos", "caval")]
#[case::persian("persian", "کتابها", "کتاب")]
#[tokio::test]
async fn stemmer(#[case] language: &str, #[case] text: &str, #[case] stems: &str) {
    assert_eq!(stemmed("stemmer", language, text).await, stems);
}

#[rstest]
#[case::armenian("Armenian", "գրքերի", "գրքերի")]
#[case::basque("Basque", "etxeetan", "etxe")]
#[case::catalan("Catalan", "gossos", "goss")]
#[case::danish("Danish", "hundene", "hund")]
#[case::dutch("Dutch", "huizen", "huiz")]
#[case::english("English", "generously", "generous")]
#[case::estonian("Estonian", "raamatutes", "raama")]
#[case::finnish("Finnish", "taloissamme", "talo")]
#[case::french("French", "continuellement", "continuel")]
#[case::german("German", "häuser", "haus")]
#[case::hungarian("Hungarian", "házakban", "ház")]
#[case::irish("Irish", "leabharlanna", "leabharlanna")]
#[case::italian("Italian", "cavalli", "cavall")]
#[case::lithuanian("Lithuanian", "knygomis", "knyg")]
#[case::norwegian("Norwegian", "hundene", "hund")]
#[case::porter("Porter", "generously", "gener")]
#[case::portuguese("Portuguese", "cavalos", "caval")]
#[case::romanian("Romanian", "copiilor", "cop")]
#[case::russian("Russian", "книгами", "книг")]
#[case::spanish("Spanish", "caballos", "caball")]
#[case::swedish("Swedish", "hundarna", "hund")]
#[case::turkish("Turkish", "kitaplar", "kitap")]
#[case::arabic("Arabic", "والكتاب", "والكتاب")]
#[tokio::test]
async fn snowball(#[case] language: &str, #[case] text: &str, #[case] stems: &str) {
    assert_eq!(stemmed("snowball", language, text).await, stems);
}

/// Words that OpenSearch's stemmers change or just leave: for each ending, the shortest and the longest of many. Edgewit's own
/// tests hold its stemmers against the same list.
const STEMS: &str = include_str!("../../../edgewit-core/src/analysis/stemmer/tests/stems.txt");

#[rstest]
#[case("german_stem")]
#[case("kstem")]
#[case("light_finnish")]
#[case("light_hungarian")]
#[case("light_norwegian")]
#[case("light_nynorsk")]
#[case("light_russian")]
#[case("light_swedish")]
#[case("minimal_english")]
#[case("minimal_french")]
#[case("minimal_galician")]
#[case("minimal_german")]
#[case("minimal_norwegian")]
#[case("minimal_nynorsk")]
#[case("minimal_portuguese")]
#[case("plural_english")]
#[case("portuguese_rslp")]
#[tokio::test]
async fn stems_of_a_list(#[case] language: &str) {
    let header = format!("[{language}]");
    let words = STEMS.lines().skip_while(|line| *line != header).skip(1);
    let (words, stems): (Vec<&str>, Vec<&str>) = words
        .take_while(|line| !line.starts_with('['))
        .map(|line| line.split_once(' ').unwrap())
        .unzip();
    assert!(!words.is_empty());

    let filter = if language == "german_stem" {
        json!(language)
    } else {
        json!({"type": "stemmer", "language": language})
    };
    let body = json!({"tokenizer": "whitespace", "filter": [filter], "text": words.join(" ")});
    let answer = ok("POST", "/_analyze", Some(&body.to_string())).await;
    let tokens = answer["tokens"].as_array().unwrap();
    let found: Vec<&str> = tokens
        .iter()
        .map(|t| t["token"].as_str().unwrap())
        .collect();
    assert_eq!(found, stems);
}

#[rstest]
#[case::dutch(json!({"type": "dutch_stem", "stem_exclusion": ["huizen"]}), "huizen fietsen", "huizen fiets")]
#[case::french(json!({"type": "french_stem", "stem_exclusion": "_none_"}), "chevaux", "cheval")]
#[case::german(json!({"type": "german_stem", "stem_exclusion": "Tiere,x"}), "Tiere tiere Haustiere", "Tiere tier haustier")]
#[case::russian(json!({"type": "russian_stem", "stem_exclusion": ["книгами"]}), "книгами", "книг")]
#[case::krovetz(json!({"type": "kstem"}), "libraries Libraries", "library Libraries")]
#[case::nepali(json!({"type": "stemmer", "language": "nepali"}), "किताबहरू", "किताब")]
#[case::any_case(json!({"type": "stemmer", "language": "LIGHT_english"}), "libraries", "library")]
#[case::snowball_by_name(json!({"type": "snowball", "name": "French"}), "continuelles", "continuel")]
#[case::snowball_german2(json!({"type": "snowball", "language": "German2"}), "haeuser", "haus")]
#[tokio::test]
async fn filters_with_settings(#[case] filter: Value, #[case] text: &str, #[case] stems: &str) {
    let body = json!({"tokenizer": "whitespace", "filter": [filter], "text": text});
    let answer = ok("POST", "/_analyze", Some(&body.to_string())).await;
    let tokens = answer["tokens"].as_array().unwrap();
    let found: Vec<&str> = tokens
        .iter()
        .map(|t| t["token"].as_str().unwrap())
        .collect();
    assert_eq!(found.join(" "), stems);
}

/// Spelled so, OpenSearch does not find the stemmer either.
#[rstest]
#[case::no_underscore("minimalgalician", "Minimalgalician")]
#[case::one_name_of_two("minimalNorwegian", "MinimalNorwegian")]
#[case::empty("", "")]
#[tokio::test]
async fn a_language_that_is_none(#[case] language: &str, #[case] class: &str) {
    let filter = json!({"type": "stemmer", "language": language});
    let body = json!({"tokenizer": "whitespace", "filter": [filter], "text": "a"});
    let (status, answer) = call("POST", "/_analyze", Some(&body.to_string())).await;
    assert_eq!(status, 400);
    let reason = format!("Invalid stemmer class specified: {class}");
    assert_eq!(answer["error"]["reason"], reason);
}
