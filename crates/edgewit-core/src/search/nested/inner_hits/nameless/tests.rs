use serde_json::json;

use super::hide_ids;

#[test]
fn objects_lose_their_id_and_documents_keep_it() {
    let group = |hits| json!({"hits": {"hits": hits}});
    let deep = group(json!([{"_id": "1", "_nested": {}}]));
    let object = json!({"_id": "1", "_nested": {}, "inner_hits": {"deep": deep}});
    let child = json!({"_id": "2", "inner_hits": {"deep": deep}});
    let mut shown = [
        json!({"_index": "a"}),
        json!({"inner_hits": {"o": group(json!([object])), "c": group(json!([child]))}}),
    ];
    hide_ids(&mut shown);
    let deep = group(json!([{"_nested": {}}]));
    let object = json!({"_nested": {}, "inner_hits": {"deep": deep}});
    let child = json!({"_id": "2", "inner_hits": {"deep": deep}});
    let expected = [
        json!({"_index": "a"}),
        json!({"inner_hits": {"o": group(json!([object])), "c": group(json!([child]))}}),
    ];
    assert_eq!(shown, expected);
}
