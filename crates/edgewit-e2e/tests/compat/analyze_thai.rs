//! Thai text, as OpenSearch 3.10.1 answers. The words of a run come from a dictionary, and Edgewit's is another one
//! (ADR 0177): these texts have the same words in both.
//! <https://docs.opensearch.org/3.10/analyzers/tokenizers/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    analyzed::{places, places_and_types},
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// The words of `text`, with a `|` between them.
async fn words(body: Value) -> String {
    let answer = ok("POST", "/_analyze", Some(&body.to_string())).await;
    let tokens = answer["tokens"].as_array().unwrap();
    let words: Vec<&str> = tokens
        .iter()
        .map(|token| token["token"].as_str().unwrap())
        .collect();
    words.join("|")
}

#[rstest]
#[case::longest_word_first("ฉันชอบกินข้าวผัด", "ฉัน|ชอบ|กิน|ข้าว|ผัด")]
#[case::word_in_a_word("น้ำในแม่น้ำเย็นมาก", "น้ำ|ใน|แม่น้ำ|เย็น|มาก")]
#[case::shorter_word_when_the_rest_needs_it("เธออ่านหนังสือพิมพ์ทุกเช้า", "เธอ|อ่าน|หนังสือพิมพ์|ทุก|เช้า")]
#[case::signs("เด็กๆ กรุงเทพฯ ฯลฯ ฿ ๏ ๚ ๛", "เด็ก|ๆ|กรุงเทพฯ|ฯลฯ")]
#[case::mark_without_a_letter("\u{E31}ก กั ก\u{E4E} \u{E4E}", "ก|กั|ก\u{E4E}")]
#[case::other_letters("ไทยabc abcไทย ไทย-ลาว ไทย.ลาว", "ไทย|abc|abc|ไทย|ไทย|ลาว|ไทย|ลาว")]
#[case::other_digits("ก1 ก๑๒ ๑๒๓ 1ก ๑.๒ ๑๒ก", "ก|1|ก|๑๒|๑๒๓|1|ก|๑.๒|๑๒|ก")]
#[case::latin(
    "can't a.b.c U.S.A. a--b foo_bar x\"y 'c' a‧b a’b",
    "can't|a.b.c|U.S.A|a|b|foo|bar|x\"y|c|a‧b|a|b"
)]
#[case::dashes("well-known a—b a-1 1-2 a−b", "well-known|a—b|a|1|1|2|a|b")]
#[case::numbers(
    "3.14 1,234.5 1'2 1\"2 1٫2 1/2 1:2 5.",
    "3.14|1,234.5|1'2|1\"2|1٫2|1|2|1|2|5"
)]
#[case::letters_and_digits(
    "ab12 12ab a1b2 1.2a a1.2 a1.b a1-b",
    "ab12|12ab|a1b2|1.2a|a1.2|a1|b|a1|b"
)]
#[case::after_a_number(
    "10% 5%a 5%5 a5% a5%b 5& 5‰ 5¢ 5£ 5° ก%",
    "10%|5%|a|5%|5|a5%|a5%|b|5&|5‰|5¢|5|5|ก"
)]
#[case::before_a_number("$5 #7 .5 €5 $5a $5-5 $ab -5 %5 '5", "5|ab|5|5|5")]
#[case::other_numbers("½ ² Ⅳ x² ²x ½a ก² Ⅳa", "x²|ก")]
#[case::marks(
    "naïve e\u{301}te\u{301} \u{301}b a\u{200D}b a\u{301}.b",
    "naïve|e\u{301}te\u{301}|b|a\u{200D}b|a\u{301}.b"
)]
#[case::japanese(
    "日本語テストひらがな漢字カタカナー 日々 日5 aカ カa あ1",
    "日本語|テスト|ひらがな|漢字|カタカナ|ー|日々|日|5|a|カ|カ|a|あ|1"
)]
#[case::other_scripts("한국어abc שלום हिन्दी ພາສາ 𐐀𐐁 😀a", "한국어abc|שלום|हिन्दी|ພາສາ|𐐀𐐁|a")]
#[case::nothing("", "")]
#[tokio::test]
async fn tokenizer(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(
        words(json!({"tokenizer": "thai", "text": text})).await,
        expected
    );
}

#[tokio::test]
async fn places_of_the_words() {
    let found = places_and_types(
        "/_analyze",
        &json!({"tokenizer": {"type": "thai"}, "text": "a แมวนอน 😀 1ไทย"}),
    )
    .await;

    assert_eq!(
        found,
        [
            "a 0-1 @0 word",
            "แมว 2-5 @1 word",
            "นอน 5-8 @2 word",
            "1 12-13 @3 word",
            "ไทย 13-16 @4 word"
        ]
    );
}

/// The stop words are left out, digits are `0` to `9`, `ๆ` is the word before it again, and marks have one spelling.
#[rstest]
#[case::stop_words("แมวนอนอยู่บนเก้าอี้ The", &["แมว 0-3 @0", "นอน 3-6 @1", "บน 10-12 @3", "เก้าอี้ 12-19 @4", "the 20-23 @5"])]
#[case::digits("๗ โมง ๑๒", &["7 0-1 @0", "โมง 2-5 @1", "12 6-8 @2"])]
#[case::repeated("เด็กๆ ดี ๆๆ", &["เด็ก 0-4 @0", "เด็ก 4-5 @1", "ดี 6-8 @2", "ดี 9-10 @3", "ดี 10-11 @4"])]
#[case::repeated_stop_word("นี้ๆ แมว", &["แมว 5-8 @2"])]
#[case::repeats_nothing("ๆ ไทย", &["ไทย 2-5 @0"])]
#[case::zero_width_space("ไท\u{200B}ย แมว\u{200B}นอน", &["ไทย 0-4 @0", "แมว 5-9 @1", "นอน 9-12 @2"])]
#[case::order_of_marks("น\u{E4D}\u{E49}า น\u{E49}\u{E4D}า น\u{E33}\u{E49} ก\u{E48}\u{E34}น", &["น้ำ 0-4 @0", "น้ำ 5-9 @1", "น้ำ 10-13 @2", "กิ่น 14-18 @3"])]
#[case::doubled_marks("ด\u{E35}\u{E35} เเปลก ก\u{E48}\u{E48}", &["ดี 0-3 @0", "แปลก 4-9 @1", "ก่ 10-13 @2"])]
#[case::long_vowel("ไทยๅ", &["ไท 0-2 @0", "ยา 2-4 @1"])]
#[tokio::test]
async fn analyzer(#[case] text: &str, #[case] expected: &[&str]) {
    let found = places("/_analyze", &json!({"analyzer": "thai", "text": text})).await;

    assert_eq!(found, expected);
}

#[tokio::test]
async fn stop_words_by_name() {
    let filter = json!([{"type": "stop", "stopwords": "_thai_"}]);
    let body = json!({"tokenizer": "whitespace", "filter": filter, "text": "ไทย และ ดี"});

    assert_eq!(
        places("/_analyze", &body).await,
        ["ไทย 0-3 @0", "ดี 8-10 @2"]
    );
}

const CAT: &str = "แมวนอนอยู่บนเก้าอี้ ๗ ตัว";

/// Whether each query finds the document, and what `highlight` marks. `s` has stop words of its own.
#[rstest]
#[case::word(json!({"match": {"t": "เก้าอี้"}}), json!({"t": ["แมวนอนอยู่บน<em>เก้าอี้</em> ๗ ตัว"]}))]
#[case::phrase(json!({"match_phrase": {"t": "นอนอยู่บน"}}),
    json!({"t": ["แมว<em>นอน</em>อยู่<em>บน</em>เก้าอี้ ๗ ตัว"]}))]
#[case::digit(json!({"match": {"t": "7"}}), json!({"t": ["แมวนอนอยู่บนเก้าอี้ <em>๗</em> ตัว"]}))]
#[case::pattern(json!({"query_string": {"query": "t:เเม*"}}),
    json!({"t": ["<em>แมว</em>นอนอยู่บนเก้าอี้ ๗ ตัว"]}))]
#[case::stop_word(json!({"match": {"t": "อยู่"}}), Value::Null)]
#[case::own_stop_words(json!({"match": {"s": "แมวอยู่"}}), json!({"s": ["แมวนอน<em>อยู่</em>บนเก้าอี้ ๗ ตัว"]}))]
#[case::part_of_a_word(json!({"match": {"t": "เก้า"}}), Value::Null)]
#[tokio::test]
async fn searches(#[case] query: Value, #[case] marked: Value) {
    let index = unique_name("thai");
    let body = json!({
        "settings": {"analysis": {"analyzer": {"own": {"type": "thai", "stopwords": ["แมว"]}}}},
        "mappings": {"properties": {
            "t": {"type": "text", "analyzer": "thai"},
            "s": {"type": "text", "analyzer": "own"},
        }},
    });
    put_index(&index, Some(&body)).await;
    let document = json!({"t": CAT, "s": CAT}).to_string();
    let path = format!("/{index}/_doc/1?refresh=true");
    assert_eq!(call("PUT", &path, Some(&document)).await.0, 201);
    let body = json!({"query": query, "highlight": {"fields": {"*": {}}}}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;

    assert_eq!(answer["hits"]["hits"][0]["highlight"], marked);
}
