use serde_json::json;

use super::source;

#[test]
fn a_source_has_what_a_statement_may_ask_of_its_hit() {
    let hit = json!({
        "_index": "a", "_id": "1", "_score": 0.5, "_source": {"k": "x"},
        "highlight": {"k": ["<em>x</em>"]}, "matched_queries": ["full text match(k, \"x\")"],
    });
    let bare = json!({"_index": "a", "_id": "2", "_score": null, "_source": {"k": "y"}});

    assert_eq!(
        source(&hit),
        json!({
            "k": "x", "_id": "1", "_index": "a", "_score": 0.5,
            "highlighted parts": {"k": ["<em>x</em>"]}, "full text match(k, \"x\")": true,
        })
    );
    assert_eq!(source(&bare), json!({"k": "y", "_id": "2", "_index": "a"}));
}
