//! The longest pieces.

use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::nothing("", &[])]
#[case::whole("over", &[1])]
#[case::longest_first("overheated", &[1, 3, 4])]
#[case::unknown_end("overx", &[0])]
#[case::only_inside("heat", &[0])]
#[case::several_bytes("éé", &[5, 6])]
#[case::at_the_limit("overoveror", &[1, 7, 8])]
#[case::over_the_limit("overoverore", &[0])]
fn a_word_is_cut_into_the_longest_pieces(#[case] word: &str, #[case] ids: &[u32]) {
    let pieces: WordPiece = serde_json::from_value(json!({
        "vocab": {
            "?": 0, "over": 1, "##he": 2, "##heat": 3, "##ed": 4, "é": 5, "##é": 6, "##over": 7, "##or": 8, "##ore": 9
        },
        "unk_token": "?",
        "max_input_chars_per_word": 10
    }))
    .unwrap();
    assert_eq!(pieces.cut(word), ids);
}

#[test]
fn a_word_has_a_hundred_characters_when_nothing_else_is_said() {
    let pieces: WordPiece =
        serde_json::from_value(json!({"vocab": {"?": 0, "a": 1, "##a": 1}, "unk_token": "?"}))
            .unwrap();
    assert_eq!(pieces.cut(&"a".repeat(100)).len(), 100);
    assert_eq!(pieces.cut(&"a".repeat(101)), [0]);
}
