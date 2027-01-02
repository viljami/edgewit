use super::*;

#[test]
fn bulk_bodies_index_each_line() {
    let body = bulk_body(&["{\"a\":1}\n".to_owned(), "{\"a\":2}".to_owned()]);
    assert_eq!(
        body,
        "{\"index\":{}}\n{\"a\":1}\n{\"index\":{}}\n{\"a\":2}\n"
    );
}

#[test]
fn searches_have_unique_names_and_object_bodies() {
    let mut searches = searches(Kind::Logs);
    searches.extend(super::searches(Kind::Readings));
    let mut names: Vec<&str> = searches.iter().map(|search| search.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), searches.len());
    assert!(searches.iter().all(|search| search.body.is_object()));
}

#[test]
fn the_index_has_the_layout_asked_for() {
    let settings = |layout| {
        let body: Value = serde_json::from_str(&index_body(layout)).unwrap();
        body["settings"].clone()
    };
    assert_eq!(
        settings(Layout::default()),
        json!({"number_of_shards": 1, "number_of_replicas": 0})
    );
    let layout = Layout {
        kind: Kind::Readings,
        shards: 12,
        replicas: 2,
    };
    assert_eq!(
        settings(layout),
        json!({"number_of_shards": 12, "number_of_replicas": 2})
    );
}
