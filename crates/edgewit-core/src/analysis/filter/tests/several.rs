//! The filters that give several tokens for one, against OpenSearch 3.10.1: `several.json` holds filters, a text of words
//! between spaces, and what `_analyze` answered, for definitions chosen by hand and at random.

use serde_json::{Value, json};

use crate::analysis::{request::parse, run::analyze};

/// `[tokenizer, filters, text, what OpenSearch answers]`, with the types of the tokens and of the errors.
#[test]
fn compounds_and_bigrams_are_as_in_opensearch() {
    let cases: Vec<(String, Value, String, String)> =
        serde_json::from_str(include_str!("compounds.json")).unwrap();
    for (tokenizer, filters, text, expected) in cases {
        let body = json!({"tokenizer": tokenizer, "filter": filters, "text": text}).to_string();
        let answer = parse(body.as_bytes(), false).and_then(|parsed| analyze(&parsed, None));
        let found = match answer {
            Ok(answer) => {
                let tokens = answer["tokens"].as_array().unwrap().iter();
                let typed =
                    tokens.map(|token| [&place(token), token["type"].as_str().unwrap()].join(" "));
                typed.collect::<Vec<_>>().join(" | ")
            }
            Err(error) => format!("! {}: {}", error.kind.as_str(), error.reason),
        };
        assert_eq!(found, expected, "{filters} of {text}");
    }
}

/// `ny 3-5 @1 x2` for a token from offset 3 to 5 at position 1 that spans two positions, or `! ` and an error's reason.
pub(super) fn answered(filters: &Value, text: &Value) -> String {
    let body = json!({"tokenizer": "whitespace", "filter": filters, "text": text});
    let answer =
        parse(body.to_string().as_bytes(), false).and_then(|parsed| analyze(&parsed, None));
    match answer {
        Ok(answer) => {
            let tokens: Vec<String> = answer["tokens"]
                .as_array()
                .unwrap()
                .iter()
                .map(place)
                .collect();
            tokens.join(" | ")
        }
        Err(error) => format!("! {}", error.reason),
    }
}

fn place(token: &Value) -> String {
    let word = token["token"].as_str().unwrap();
    let place = format!(
        "{word} {}-{} @{}",
        token["start_offset"], token["end_offset"], token["position"]
    );
    match token.get("positionLength") {
        Some(length) => format!("{place} x{length}"),
        None => place,
    }
}

#[test]
fn tokens_are_as_in_opensearch() {
    let cases: Vec<(Value, Value, String)> =
        serde_json::from_str(include_str!("several.json")).unwrap();
    for (filters, text, expected) in cases {
        assert_eq!(answered(&filters, &text), expected, "{filters} of {text}");
    }
}
