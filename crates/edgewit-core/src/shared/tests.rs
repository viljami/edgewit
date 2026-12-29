use super::*;

type Map = SharedMap<String, u32>;

fn one() -> Map {
    Map::from([("a".to_owned(), 1)])
}

#[test]
fn clones_share_the_map_until_one_changes() {
    let first = one();
    let mut second = first.clone();
    assert!(Arc::ptr_eq(&first.0, &second.0));
    assert_eq!(second.get("a"), Some(&1));
    assert!(Arc::ptr_eq(&first.0, &second.0), "a read copies nothing");
    second.insert("b".to_owned(), 2);
    assert_eq!(first, one(), "the other keeps what it had");
    assert_ne!(first, second);
    assert_eq!(second.len(), 2);
}

#[test]
fn a_map_alone_changes_in_place() {
    let mut map = one();
    let before = Arc::as_ptr(&map.0);
    for (_, value) in &mut map {
        *value += 1;
    }
    assert_eq!(map.get("a"), Some(&2));
    assert_eq!(Arc::as_ptr(&map.0), before);
}

#[test]
fn maps_with_the_same_entries_are_equal() {
    assert_eq!(one(), one());
    assert_ne!(one(), Map::new());
    assert!(Map::default().is_empty());
    assert!(!one().is_empty());
}

#[test]
fn its_entries_go_in_and_out() {
    let shared = one();
    let kept = shared.clone();
    let entries: Vec<_> = shared.into_iter().collect();
    assert_eq!(entries, [("a".to_owned(), 1)]);
    let again: Map = entries.into_iter().collect();
    assert_eq!(again, kept);
    let listed: Vec<_> = (&kept).into_iter().collect();
    assert_eq!(listed, [(&"a".to_owned(), &1)]);
}

#[test]
fn it_is_stored_as_a_plain_map() {
    let text = serde_json::to_string(&one()).unwrap();
    assert_eq!(text, r#"{"a":1}"#);
    assert_eq!(serde_json::from_str::<Map>(&text).unwrap(), one());
}
