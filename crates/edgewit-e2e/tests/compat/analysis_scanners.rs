//! The tokenizers whose tables come from Lucene, and the `snowball` analyzer, as OpenSearch 3.10.1 answers them.
//! <https://docs.opensearch.org/3.10/analyzers/tokenizers/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    analyzed::{places, places_and_types},
    call::ok,
    index::{delete_index_quietly, unique_name},
};

/// A new index with `settings` in `index.analysis` and the fields `properties`.
async fn index(analysis: &Value, properties: &Value) -> String {
    let index = unique_name("analysis-scanners");
    let body = json!({"settings": {"analysis": analysis}, "mappings": {"properties": properties}});
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    index
}

#[rstest]
#[case::classic(json!({"type": "classic"}), "The 2 QUICK Brown-Foxes jumped over the lazy dog's bone.", &["The 0-3 @0 <ALPHANUM>", "2 4-5 @1 <ALPHANUM>", "QUICK 6-11 @2 <ALPHANUM>", "Brown 12-17 @3 <ALPHANUM>", "Foxes 18-23 @4 <ALPHANUM>", "jumped 24-30 @5 <ALPHANUM>", "over 31-35 @6 <ALPHANUM>", "the 36-39 @7 <ALPHANUM>", "lazy 40-44 @8 <ALPHANUM>", "dog's 45-50 @9 <APOSTROPHE>", "bone 51-55 @10 <ALPHANUM>"])]
#[case::classic_types(json!({"type": "classic"}), "AT&T of the U.S.A. asks O'Neil at www.example.com. or i.b.m. or me@example.com about XL-500 and 東京ab", &["AT&T 0-4 @0 <COMPANY>", "of 5-7 @1 <ALPHANUM>", "the 8-11 @2 <ALPHANUM>", "U.S.A. 12-18 @3 <ACRONYM>", "asks 19-23 @4 <ALPHANUM>", "O'Neil 24-30 @5 <APOSTROPHE>", "at 31-33 @6 <ALPHANUM>", "www.example.com 34-50 @7 <HOST>", "or 51-53 @8 <ALPHANUM>", "i.b.m. 54-60 @9 <ACRONYM>", "or 61-63 @10 <ALPHANUM>", "me@example.com 64-78 @11 <EMAIL>", "about 79-84 @12 <ALPHANUM>", "XL-500 85-91 @13 <NUM>", "and 92-95 @14 <ALPHANUM>", "東 96-97 @15 <CJ>", "京 97-98 @16 <CJ>", "ab 98-100 @17 <ALPHANUM>"])]
#[case::classic_numbers(json!({"type": "classic"}), "10.0.0.1 1,234.5 2020-01-02 a_1 1_a_2 ab-cd ab-12", &["10.0.0.1 0-8 @0 <HOST>", "1,234.5 9-16 @1 <NUM>", "2020-01-02 17-27 @2 <NUM>", "a_1 28-31 @3 <NUM>", "1_a_2 32-37 @4 <NUM>", "ab 38-40 @5 <ALPHANUM>", "cd 41-43 @6 <ALPHANUM>", "ab-12 44-49 @7 <NUM>"])]
#[case::classic_leaves_long_words_out(json!({"type": "classic", "max_token_length": 4}), "some words are longer me@example.com end", &["some 0-4 @0 <ALPHANUM>", "are 11-14 @2 <ALPHANUM>", "end 37-40 @5 <ALPHANUM>"])]
#[case::classic_dot_at_the_limit(json!({"type": "classic", "max_token_length": 5}), "ab.c. abc.d. x", &["ab.c 0-5 @0 <HOST>", "x 13-14 @2 <ALPHANUM>"])]
#[case::url(json!({"type": "uax_url_email"}), "Email me at john.smith@global-international.com or see https://example.com:8080/a/b?q=1&r=%20#top.", &["Email 0-5 @0 <ALPHANUM>", "me 6-8 @1 <ALPHANUM>", "at 9-11 @2 <ALPHANUM>", "john.smith@global-international.com 12-47 @3 <EMAIL>", "or 48-50 @4 <ALPHANUM>", "see 51-54 @5 <ALPHANUM>", "https://example.com:8080/a/b?q=1&r=%20#top. 55-98 @6 <URL>"])]
#[case::url_without_a_scheme(json!({"type": "uax_url_email"}), "example.com www.example.museum/x example.nope example.com-x 10.0.0.1/a 10.0.0.1", &["example.com 0-11 @0 <URL>", "www.example.museum/x 12-32 @1 <URL>", "example.nope 33-45 @2 <ALPHANUM>", "example.com 46-57 @3 <ALPHANUM>", "x 58-59 @4 <ALPHANUM>", "10.0.0.1/a 60-70 @5 <URL>", "10.0.0.1 71-79 @6 <URL>"])]
#[case::url_schemes(json!({"type": "uax_url_email"}), "ftp://a.b/c file:///etc/hosts HTTP://EXAMPLE.ORG http://[2001:db8::1]:80/ gopher://a.com", &["ftp://a.b/c 0-11 @0 <URL>", "file:///etc/hosts 12-29 @1 <URL>", "HTTP://EXAMPLE.ORG 30-48 @2 <URL>", "http://[2001:db8::1]:80/ 49-73 @3 <URL>", "gopher 74-80 @4 <ALPHANUM>", "a.com 83-88 @5 <URL>"])]
#[case::url_ends(json!({"type": "uax_url_email"}), "(http://example.com/a_(b)), <http://example.com/x>; example.co. example.com!", &["http://example.com/a_ 1-22 @0 <URL>", "b 23-24 @1 <ALPHANUM>", "http://example.com/x 29-49 @2 <URL>", "example.co. 52-63 @3 <URL>", "example.com 64-75 @4 <URL>"])]
#[case::url_mailto(json!({"type": "uax_url_email"}), "mailto:me@example.com mailto:x MAILTO:a@b.org,c@d.org", &["mailto 0-6 @0 <ALPHANUM>", "me@example.com 7-21 @1 <EMAIL>", "mailto:x 22-30 @2 <ALPHANUM>", "MAILTO 31-37 @3 <ALPHANUM>", "a@b.org 38-45 @4 <EMAIL>", ",c@d.org 45-53 @5 <EMAIL>"])]
#[case::url_mail_with_quotes(json!({"type": "uax_url_email"}), "\"john smith\"@example.com a@[10.0.0.1] a@b a..b@c.com", &["\"john smith\"@example.com 0-24 @0 <EMAIL>", "a@[10.0.0.1] 25-37 @1 <EMAIL>", "a 38-39 @2 <ALPHANUM>", "b 40-41 @3 <ALPHANUM>", "a..b@c.com 42-52 @4 <EMAIL>"])]
#[case::url_words(json!({"type": "uax_url_email"}), "1.5 don't ひら カタカナ 한국어 ภาษาไทย 中 👨\u{200d}👩\u{200d}👧 a:b", &["1.5 0-3 @0 <NUM>", "don't 4-9 @1 <ALPHANUM>", "ひ 10-11 @2 <HIRAGANA>", "ら 11-12 @3 <HIRAGANA>", "カタカナ 13-17 @4 <KATAKANA>", "한국어 18-21 @5 <HANGUL>", "ภาษาไทย 22-29 @6 <SOUTHEAST_ASIAN>", "中 30-31 @7 <IDEOGRAPHIC>", "👨\u{200d}👩\u{200d}👧 32-40 @8 <EMOJI>", "a:b 41-44 @9 <ALPHANUM>"])]
#[case::url_max_token_length(json!({"type": "uax_url_email", "max_token_length": 7}), "http://example.com/a me@example.com jumped-over", &["http 0-4 @0 <ALPHANUM>", "example 7-14 @1 <ALPHANUM>", "com 15-18 @2 <ALPHANUM>", "a 19-20 @3 <ALPHANUM>", "me 21-23 @4 <ALPHANUM>", "example 24-31 @5 <ALPHANUM>", "com 32-35 @6 <ALPHANUM>", "jumped 36-42 @7 <ALPHANUM>", "over 43-47 @8 <ALPHANUM>"])]
#[case::url_max_token_length_of_1(json!({"type": "uax_url_email", "max_token_length": 1}), "ab 😀 c", &["a 0-1 @0 <ALPHANUM>", "b 1-2 @1 <ALPHANUM>"])]
#[case::standard_emoji(json!({"type": "standard"}), "👨\u{200d}👩\u{200d}👧 a👍🏽b 🇫🇮🇸🇪 1\u{fe0f}\u{20e3} ☺\u{fe0f} © 😀\u{200d}", &["👨\u{200d}👩\u{200d}👧 0-8 @0 <EMOJI>", "a 9-10 @1 <ALPHANUM>", "👍🏽 10-14 @2 <EMOJI>", "b 14-15 @3 <ALPHANUM>", "🇫🇮 16-20 @4 <EMOJI>", "🇸🇪 20-24 @5 <EMOJI>", "1\u{fe0f}\u{20e3} 25-28 @6 <EMOJI>", "☺\u{fe0f} 29-31 @7 <EMOJI>", "© 32-33 @8 <EMOJI>", "😀\u{200d} 34-37 @9 <EMOJI>"])]
#[case::standard_marks(json!({"type": "standard"}), "ไทย\u{301} e\u{301}a 中\u{feff} ½ ½\u{301} so\u{ad}ft", &["ไทย\u{301} 0-4 @0 <SOUTHEAST_ASIAN>", "e\u{301}a 5-8 @1 <ALPHANUM>", "中\u{feff} 9-11 @2 <IDEOGRAPHIC>", "so\u{ad}ft 17-22 @3 <ALPHANUM>"])]
#[case::standard_splits_emoji(json!({"type": "standard", "max_token_length": 5}), "👨\u{200d}👩\u{200d}👧 ภาษาไทย", &["👨\u{200d}👩 0-5 @0 <EMOJI>", "\u{200d}👧 5-8 @1 <EMOJI>", "ภาษาไ 9-14 @2 <SOUTHEAST_ASIAN>", "ทย 14-16 @3 <SOUTHEAST_ASIAN>"])]
#[tokio::test]
async fn tokenizers(#[case] tokenizer: Value, #[case] text: &str, #[case] expected: &[&str]) {
    let body = json!({"tokenizer": tokenizer, "text": text});

    assert_eq!(places_and_types("/_analyze", &body).await, expected);
}

#[rstest]
#[case::english(json!({}), "The runners' and John's houses of ISTANBUL were hopping generously", &["runner 4-11 @1", "john 17-23 @3", "hous 24-30 @4", "istanbul 34-42 @6", "were 43-47 @7", "hop 48-55 @8", "generous 56-66 @9"])]
#[case::english_without_stop_words(json!({"stopwords": "_none_"}), "The runners' and John's houses of ISTANBUL were hopping generously", &["the 0-3 @0", "runner 4-11 @1", "and 13-16 @2", "john 17-23 @3", "hous 24-30 @4", "of 31-33 @5", "istanbul 34-42 @6", "were 43-47 @7", "hop 48-55 @8", "generous 56-66 @9"])]
#[case::own_stop_words(json!({"stopwords": ["runners"]}), "The runners' and John's houses of ISTANBUL were hopping generously", &["the 0-3 @0", "and 13-16 @2", "john 17-23 @3", "hous 24-30 @4", "of 31-33 @5", "istanbul 34-42 @6", "were 43-47 @7", "hop 48-55 @8", "generous 56-66 @9"])]
#[case::porter(json!({"language": "Porter"}), "The runners' and John's houses of ISTANBUL were hopping generously", &["the 0-3 @0", "runner 4-11 @1", "and 13-16 @2", "john 17-23 @3", "hous 24-30 @4", "of 31-33 @5", "istanbul 34-42 @6", "were 43-47 @7", "hop 48-55 @8", "gener 56-66 @9"])]
#[case::dutch(json!({"language": "Dutch"}), "De huizen en het lopen van John's vrienden", &["huiz 3-9 @1", "lop 17-22 @4", "john' 27-33 @6", "vriend 34-42 @7"])]
#[case::german(json!({"language": "German"}), "Die Häuser und die Mädchen liefen schnell", &["haus 4-10 @1", "madch 19-26 @4", "lief 27-33 @5", "schnell 34-41 @6"])]
#[case::german2(json!({"language": "German2"}), "Die Haeuser und die Maedchen liefen schnell", &["haus 4-11 @1", "madch 20-28 @4", "lief 29-35 @5", "schnell 36-43 @6"])]
#[case::french(json!({"language": "French"}), "Les maisons et les chevaux couraient", &["maison 4-11 @1", "cheval 19-26 @4", "cour 27-36 @5"])]
#[case::turkish(json!({"language": "Turkish"}), "ISPARTA ve evlerimizden Işıklar", &["ıspar 0-7 @0", "ve 8-10 @1", "ev 11-23 @2", "ışık 24-31 @3"])]
#[case::swedish_has_no_stop_words(json!({"language": "Swedish"}), "Och husen på gatorna", &["och 0-3 @0", "hus 4-9 @1", "på 10-12 @2", "gat 13-20 @3"])]
#[case::by_name(json!({"name": "Finnish"}), "Talot ja ihmisten taloissa", &["talo 0-5 @0", "ja 6-8 @1", "ihmist 9-17 @2", "talo 18-26 @3"])]
#[case::language_before_name(json!({"name": "Finnish", "language": "English"}), "Talot houses", &["talot 0-5 @0", "hous 6-12 @1"])]
#[tokio::test]
async fn snowball(#[case] settings: Value, #[case] text: &str, #[case] expected: &[&str]) {
    let mut analyzer = json!({"type": "snowball"});
    for (name, value) in settings.as_object().unwrap() {
        analyzer[name] = value.clone();
    }
    let index = index(&json!({"analyzer": {"it": analyzer}}), &json!({})).await;

    let body = json!({"analyzer": "it", "text": text});
    let found = places(&format!("/{index}/_analyze"), &body).await;
    delete_index_quietly(&index).await;

    assert_eq!(found, expected);
}

/// Fields that keep addresses whole, and one with the built-in analyzer.
#[rstest]
#[case::mail(json!({"match": {"links": "me@example.com"}}), &["1"])]
#[case::url(json!({"match": {"links": "see https://example.com/a?b=1"}}), &["2"])]
#[case::part_of_a_url(json!({"match": {"links": "example.com"}}), &[])]
#[case::host(json!({"match": {"names": "WWW.example.com"}}), &["2"])]
#[case::snowball(json!({"match": {"stems": "generously"}}), &["1"])]
#[case::analyzer_of_a_query(json!({"match": {"words": {"query": "Running", "analyzer": "snowball"}}}), &["2"])]
#[tokio::test]
async fn searches(#[case] query: Value, #[case] ids: &[&str]) {
    let analysis = json!({"analyzer": {
        "links": {"tokenizer": "uax_url_email", "filter": ["lowercase"]},
        "names": {"tokenizer": "classic", "filter": ["lowercase"]},
    }});
    let field = |analyzer: &str| json!({"type": "text", "analyzer": analyzer});
    let properties = json!({
        "links": field("links"), "names": field("names"), "stems": field("snowball"), "words": {"type": "text"},
    });
    let index = index(&analysis, &properties).await;
    for (id, text) in [
        (1, "Write to Me@Example.com, a generous man"),
        (
            2,
            "He will run https://example.com/a?b=1 or www.example.com.",
        ),
    ] {
        let doc = json!({"links": text, "names": text, "stems": text, "words": text});
        let path = format!("/{index}/_create/{id}?refresh=true");
        let (status, answer) = crate::call::call("PUT", &path, Some(&doc.to_string())).await;
        assert_eq!(status, 201, "{answer}");
    }

    let body = json!({"query": query}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;

    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let found: Vec<&str> = hits.map(|hit| hit["_id"].as_str().unwrap()).collect();
    assert_eq!(found, ids);
}
