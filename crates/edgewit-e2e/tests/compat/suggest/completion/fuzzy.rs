//! `fuzzy` and `regex`: texts that start with something like the prefix, or as a regular expression says.

use serde_json::{Value, json};

use super::{index, starting, suggested, with};
use crate::index::delete_index_quietly;

async fn words() -> String {
    let texts = [
        ("nobel", 1),
        ("noble", 2),
        ("novel", 3),
        ("nobility", 0),
        ("no", 5),
        ("nibble", 6),
        ("mobile", 7),
        ("né", 8),
        ("nébuleuse", 9),
        ("néon tube", 10),
        ("onboard", 11),
        ("nobel prize", 12),
    ];
    let docs: Vec<Value> = texts
        .iter()
        .map(|(text, weight)| json!({"s": {"input": text, "weight": weight}}))
        .collect();
    index(1, json!({"s": {"type": "completion"}}), &docs).await
}

#[tokio::test]
async fn a_prefix_with_edits() {
    let index = words().await;
    let fuzzy = |text: &str, options: Value| starting(text, &json!({"fuzzy": options}));
    let shown = suggested(
        &index,
        vec![
            ("true", fuzzy("nobel", json!(true))),
            ("false", fuzzy("nibel", json!(false))),
            ("no options", fuzzy("nibel", json!({}))),
            ("two letters", fuzzy("ni", json!({}))),
            ("three letters", fuzzy("nib", json!({}))),
            ("another first letter", fuzzy("mobel", json!({}))),
            ("a letter more", fuzzy("noobel", json!({}))),
            ("two swapped", fuzzy("nboel", json!({}))),
            (
                "two swapped in two edits",
                fuzzy("nboel", json!({"transpositions": false})),
            ),
            ("no edits", fuzzy("nibel", json!({"fuzziness": 0}))),
            ("two edits", fuzzy("nibel", json!({"fuzziness": 2}))),
            (
                "two edits as a text",
                fuzzy("nibel", json!({"fuzziness": "2"})),
            ),
            ("three edits", fuzzy("nibel", json!({"fuzziness": 3}))),
            ("auto", fuzzy("nibel", json!({"fuzziness": "AUTO"}))),
            (
                "auto of its own",
                fuzzy("nibel", json!({"fuzziness": "AUTO:0,2"})),
            ),
            (
                "the first may change",
                fuzzy("mobel", json!({"prefix_length": 0})),
            ),
            (
                "the first three stay",
                fuzzy("nibel", json!({"prefix_length": 3})),
            ),
            (
                "more stay than it has",
                fuzzy("nob", json!({"prefix_length": 9})),
            ),
            ("short ones too", fuzzy("ni", json!({"min_length": 1}))),
            ("long ones only", fuzzy("nibel", json!({"min_length": 6}))),
            ("two words", fuzzy("nobel prixe", json!({}))),
            ("the space is a letter", fuzzy("nobelprize", json!({}))),
            ("two bytes are two edits", fuzzy("neb", json!({}))),
            (
                "one letter is one edit",
                fuzzy("neb", json!({"unicode_aware": true})),
            ),
            ("beyond ascii", fuzzy("nébo", json!({}))),
            (
                "beyond ascii by letters",
                fuzzy("nébo", json!({"unicode_aware": true})),
            ),
            (
                "few states",
                fuzzy("nibel", json!({"max_determinized_states": 5})),
            ),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_regular_expression() {
    let index = words().await;
    let regex = |text: &str, options: Value| with(json!({"regex": text}), &options);
    let shown = suggested(
        &index,
        vec![
            ("letters", regex("nob", json!({}))),
            ("a class", regex("n[io]b+l", json!({}))),
            ("any", regex("n.b", json!({}))),
            ("a part", regex("bel", json!({}))),
            ("two words", regex("nobel.p", json!({}))),
            ("in capitals", regex("NOB", json!({}))),
            ("beyond ascii", regex("né", json!({}))),
            ("two bytes", regex("n..b", json!({}))),
            ("a choice", regex("(mob|on)", json!({}))),
            ("empty", regex("", json!({}))),
            (
                "any string",
                regex("no@", json!({"regex": {"flags": "ANYSTRING"}})),
            ),
            (
                "no flags",
                regex("no@", json!({"regex": {"flags": "NONE"}})),
            ),
            (
                "flags as a number",
                regex("no@", json!({"regex": {"flags": 8}})),
            ),
            (
                "unknown flags",
                regex("no", json!({"regex": {"flags": "x"}})),
            ),
            ("a mistake", regex("n(", json!({}))),
            (
                "few states",
                regex("n.*b", json!({"regex": {"max_determinized_states": 100}})),
            ),
            (
                "a prefix goes first",
                with(json!({"regex": "nob", "prefix": "mo"}), &json!({})),
            ),
            (
                "a text shows",
                with(json!({"regex": "nob", "text": "mo"}), &json!({})),
            ),
            ("fuzzy", regex("nob", json!({"fuzzy": true}))),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}
