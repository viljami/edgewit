use super::*;

#[test]
fn every_write_is_counted() {
    let mut table = Table::default();
    assert!(table.is_unused());
    assert_eq!(table.put("a", 1), (1, 0));
    assert!(!table.is_unused());
    assert_eq!(table.put("b", 2), (1, 1));
    let updated = json!({"_index": "i", "_id": "a", "_version": 2, "result": "updated", "forced_refresh": true,
        "_shards": {"total": 1, "successful": 1, "failed": 0}, "_seq_no": 2, "_primary_term": 1});
    assert_eq!(table.update("i", "a", 3), updated);
    assert_eq!(table.get("a"), Some(&3));

    let gone = table.remove("i", "a");
    assert_eq!(
        (&gone["result"], &gone["_version"], &gone["_seq_no"]),
        (&json!("deleted"), &json!(3), &json!(3))
    );
    let missing = table.remove("i", "a");
    assert_eq!(
        (
            &missing["result"],
            &missing["_version"],
            &missing["_seq_no"]
        ),
        (&json!("not_found"), &json!(1), &json!(4))
    );
    assert_eq!(table.iter().collect::<Vec<_>>(), [(&"b".to_owned(), &2)]);
}
