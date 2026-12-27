use rstest::rstest;

use super::*;

fn detector(name: &str, more: &Value) -> Definition {
    let mut body = json!({
        "name": name, "time_field": "t", "indices": ["i"],
        "detection_interval": {"period": {"interval": 1, "unit": "Minutes"}}
    });
    for (name, value) in more.as_object().into_iter().flatten() {
        body[name] = value.clone();
    }
    Definition::parse(&body).expect("a detector")
}

fn put(stored: &mut Stored, id: &str, new: Definition) -> Result<Entry, Refusal> {
    let is = stored.detectors.contains_key(id);
    write(stored, id, (new, None), is).cloned()
}

#[test]
fn a_name_is_taken_by_others_only() {
    let mut stored = Stored::default();
    assert!(put(&mut stored, "1", detector("a", &json!({}))).is_ok());
    let refusal = put(&mut stored, "2", detector("a", &json!({}))).expect_err("a refusal");
    let reason =
        "Cannot create anomaly detector with name [a] as it's already used by another detector";
    assert_eq!((refusal.status, refusal.reason.as_str()), (409, reason));
    let again = put(&mut stored, "1", detector("a", &json!({}))).expect("a new version");
    assert_eq!((again.version, again.seq_no), (2, 1));
}

#[rstest]
#[case::with_categories(json!({"category_field": ["c"]}), 10, "Can't create more than 10 multi-entity anomaly detectors.")]
#[case::without(json!({}), 1000, "Can't create more than 1000 single-entity anomaly detectors.")]
fn there_are_so_many_detectors_of_a_kind(
    #[case] kind: Value,
    #[case] most: usize,
    #[case] reason: &str,
) {
    let mut stored = Stored::default();
    let first = put(&mut stored, "0", detector("0", &kind)).expect("a detector");
    for at in 1..most {
        let mut another = first.clone();
        another.detector["name"] = json!(at.to_string());
        stored.put(&at.to_string(), another);
    }
    let refusal = put(&mut stored, "x", detector("x", &kind)).expect_err("a refusal");
    assert_eq!(refusal.reason, reason);
    // Those that are there can change.
    assert!(put(&mut stored, "0", detector("y", &kind)).is_ok());
}

#[rstest]
#[case::another_name(detector("b", &json!({})), true)]
#[case::other_documents(detector("a", &json!({"filter_query": {"term": {"a": 1}}})), false)]
fn what_was_learnt_is_kept_for_the_same_stream(#[case] new: Definition, #[case] is_kept: bool) {
    let mut stored = Stored::default();
    put(&mut stored, "1", detector("a", &json!({}))).expect("a detector");
    stored.get_mut("1").expect("the detector").since = 5;
    let entry = put(&mut stored, "1", new).expect("a new version");
    assert_eq!(entry.since == 5, is_kept);
}
