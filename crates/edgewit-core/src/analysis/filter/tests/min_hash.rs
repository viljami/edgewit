//! `min_hash` against OpenSearch 3.10.1: `min_hash.json` holds filters, a text or several, and the tokens that `_analyze`
//! answered, for settings chosen by hand and at random.

use rstest::rstest;
use serde_json::{Value, json};

use crate::analysis::{request::parse, run::analyze};

/// The tokens as `57ec.. 3-5 @1`: the UTF-16 units in hex, the offsets and the position.
fn tokens(filters: &Value, text: &Value) -> String {
    let body = json!({"tokenizer": "whitespace", "filter": filters, "text": text}).to_string();
    let answer = parse(body.as_bytes(), false).and_then(|parsed| analyze(&parsed, None));
    let answer = answer.unwrap();
    let tokens = answer["tokens"].as_array().unwrap().iter().map(|token| {
        assert_eq!(token["type"], "MIN_HASH");
        let units = token["token"].as_str().unwrap().encode_utf16();
        format!(
            "{} {}-{} @{}",
            units
                .map(|unit| format!("{unit:04x}"))
                .collect::<Vec<_>>()
                .concat(),
            token["start_offset"],
            token["end_offset"],
            token["position"]
        )
    });
    tokens.collect::<Vec<_>>().join(" | ")
}

#[test]
fn hashes_are_as_in_opensearch() {
    let cases: Vec<(Value, Value, String)> =
        serde_json::from_str(include_str!("min_hash.json")).unwrap();
    for (filters, text, expected) in cases {
        assert_eq!(tokens(&filters, &text), expected, "{filters} of {text}");
    }
}

#[rstest]
#[case::few(json!({"hash_count": 9, "bucket_count": 9}), None)]
// The filter makes them; `_analyze` does not show that many.
#[case::as_many_as_there_can_be(
    json!({"hash_count": 16_384, "bucket_count": 1}),
    Some("The number of tokens produced by calling _analyze has exceeded the allowed maximum of [10000]. This limit \
          can be set by changing the [index.analyze.max_token_count] index level setting.")
)]
#[case::one_more(
    json!({"hash_count": 16_385, "bucket_count": 1}),
    Some("[min_hash] hash_count * bucket_count * hash_set_size must be less than or equal to: [16384] but was [16385]")
)]
// 2^64, which is 0 in a Java `long`.
#[case::more_than_a_long_holds(
    json!({"hash_count": 1_073_741_824, "bucket_count": 1_073_741_824, "hash_set_size": 16}),
    Some("[min_hash] hash_count * bucket_count * hash_set_size must be less than or equal to: [16384] but was \
          [9223372036854775807]")
)]
fn the_tokens_of_a_text_are_limited(#[case] mut filter: Value, #[case] refused: Option<&str>) {
    filter["type"] = json!("min_hash");
    let body = json!({"tokenizer": "whitespace", "filter": [filter], "text": "fox"}).to_string();
    let answer = parse(body.as_bytes(), false).and_then(|parsed| analyze(&parsed, None));

    assert_eq!(answer.err().map(|error| error.reason).as_deref(), refused);
}
