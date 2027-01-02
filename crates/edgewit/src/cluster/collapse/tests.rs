use serde_json::{Value, json};

use super::{group, inner_hits};

#[test]
fn inner_hits_are_named_after_the_field_and_show_three_by_default() {
    let given = json!([{"name": "recent", "size": 1, "sort": [{"n": "desc"}]}, {}]);
    let found = inner_hits(&given, "tag");
    let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["recent", "tag"]);
    assert_eq!(found[0].1.get("size"), Some(&json!(1)));
    assert_eq!(found[1].1.get("size"), Some(&json!(3)));
}

#[test]
fn a_group_is_the_query_filtered_to_its_value() {
    let (_, options) = inner_hits(&json!({"size": 2}), "tag").remove(0);
    let body: Value = serde_json::from_slice(&group(
        &options,
        &json!({"match_all": {}}),
        ("tag", &json!("t1")),
        &[],
    ))
    .expect("JSON");
    assert_eq!(
        body,
        json!({"size": 2, "query": {"bool": {"must": [{"match_all": {}}], "filter": [{"term": {"tag": {"value": "t1"}}}]}}})
    );
}
