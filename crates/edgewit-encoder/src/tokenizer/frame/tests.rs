//! The marks around a text, in each way to write them.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn template() -> Value {
    json!({
        "type": "TemplateProcessing",
        "single": [
            {"SpecialToken": {"id": "<s>", "type_id": 0}}, {"Sequence": {"id": "A", "type_id": 0}},
            {"SpecialToken": {"id": "</s>", "type_id": 0}}, {"SpecialToken": {"id": "gone", "type_id": 0}}
        ],
        "special_tokens": {"<s>": {"id": "<s>", "ids": [0, 9]}, "</s>": {"id": "</s>", "ids": [2]}}
    })
}

#[rstest]
#[case::bert(json!({"type": "BertProcessing", "sep": ["s", 2], "cls": ["c", 1]}), &[1], &[2])]
#[case::roberta(json!({"type": "RobertaProcessing", "sep": ["s", 2], "cls": ["c", 1], "trim_offsets": true}), &[1], &[2])]
#[case::template(template(), &[0, 9], &[2])]
#[case::nothing(json!({"type": "ByteLevel", "trim_offsets": true}), &[], &[])]
#[case::several(
    json!({"type": "Sequence", "processors": [{"type": "BertProcessing", "sep": ["s", 4], "cls": ["c", 3]}, template()]}),
    &[0, 9, 3],
    &[4, 2]
)]
fn the_marks_are_read(#[case] json: Value, #[case] before: &[u32], #[case] after: &[u32]) {
    let written: Written = serde_json::from_value(json).unwrap();
    let frame = written.read();
    assert_eq!(
        (frame.before.as_slice(), frame.after.as_slice()),
        (before, after)
    );
}

fn pair(between: &[u32], after: &[u32], kind: usize) -> Pair {
    let (between, after) = (between.to_vec(), after.to_vec());
    Pair {
        between,
        after,
        kind,
    }
}

fn template_of(pair: &Value) -> Value {
    let mut template = template();
    template["pair"] = pair.clone();
    template
}

#[rstest]
#[case::bert(json!({"type": "BertProcessing", "sep": ["s", 2], "cls": ["c", 1]}), Some(pair(&[2], &[2], 1)))]
#[case::roberta(json!({"type": "RobertaProcessing", "sep": ["s", 2], "cls": ["c", 1]}), Some(pair(&[2, 2], &[2], 0)))]
#[case::template(
    template_of(&json!([
        {"SpecialToken": {"id": "<s>", "type_id": 0}}, {"Sequence": {"id": "A", "type_id": 0}},
        {"SpecialToken": {"id": "</s>", "type_id": 0}}, {"SpecialToken": {"id": "gone", "type_id": 0}},
        {"Sequence": {"id": "B", "type_id": 1}}, {"SpecialToken": {"id": "<s>", "type_id": 1}}
    ])),
    Some(pair(&[2], &[0, 9], 1))
)]
#[case::template_for_one(template(), None)]
#[case::nothing(json!({"type": "ByteLevel"}), None)]
#[case::several(
    json!({"type": "Sequence", "processors": [
        {"type": "ByteLevel"}, {"type": "BertProcessing", "sep": ["s", 4], "cls": ["c", 3]}
    ]}),
    Some(pair(&[4], &[4], 1))
)]
fn the_marks_of_two_texts_are_read(#[case] json: Value, #[case] expected: Option<Pair>) {
    let written: Written = serde_json::from_value(json).unwrap();
    assert_eq!(written.pair(), expected);
}
