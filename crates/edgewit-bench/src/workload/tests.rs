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
    let searches = searches();
    let mut names: Vec<&str> = searches.iter().map(|search| search.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), searches.len());
    assert!(searches.iter().all(|search| search.body.is_object()));
}
