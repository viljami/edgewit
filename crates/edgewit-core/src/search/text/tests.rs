use super::*;
use crate::analysis::Analyzer;

#[test]
fn repeated_tokens_merge_in_first_seen_order() {
    let tokens = Analyzer::standard().analyze("fox dog fox the fox");
    assert_eq!(repeated(&tokens), [("fox", 3), ("dog", 1), ("the", 1)]);
}
