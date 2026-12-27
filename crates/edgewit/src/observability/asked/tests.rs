use rstest::rstest;

use super::*;

fn asked(query: &[(&str, &str)]) -> Result<Asked, OpenSearchError> {
    let query: Vec<(String, String)> = query
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    Asked::read(&query, 100)
}

fn search(query: &[(&str, &str)]) -> Result<Value, OpenSearchError> {
    asked(query)?.search("t", &[])
}

#[rstest]
#[case::nothing(&[], json!([{"lastUpdatedTimeMs": {"order": "asc"}}]), (0, 100))]
#[case::a_time(
    &[("sortField", "createdTimeMs"), ("sortOrder", "Desc"), ("fromIndex", "5"), ("maxItems", "7")],
    json!([{"createdTimeMs": {"order": "desc"}}]),
    (5, 7)
)]
#[case::names_of_types(
    &[("sortField", "name"), ("objectType", "timestamp,notebook")],
    json!([{"notebook.name.keyword": {"order": "asc"}}, {"timestamp.name.keyword": {"order": "asc"}}]),
    (0, 100)
)]
#[case::a_name_without_types(&[("sortField", "name")], json!([]), (0, 100))]
#[case::numbers_that_are_none(
    &[("fromIndex", "x"), ("maxItems", "99999999999")],
    json!([{"lastUpdatedTimeMs": {"order": "asc"}}]),
    (0, 100)
)]
fn a_list_is_sorted_and_cut(
    #[case] query: &[(&str, &str)],
    #[case] sort: Value,
    #[case] (from, size): (u64, u64),
) {
    let search = search(query).unwrap();
    assert_eq!(search["sort"], sort);
    assert_eq!(
        (&search["from"], &search["size"]),
        (&json!(from), &json!(size))
    );
}

#[rstest]
#[case::types(
    &[("objectType", "application,x")],
    json!([]),
    json!([{"exists": {"field": "application"}}, {"exists": {"field": "none"}}])
)]
#[case::a_name(
    &[("objectType", "timestamp"), ("name", "a b")],
    json!([]),
    json!([
        {"exists": {"field": "timestamp"}},
        {"match": {"timestamp.name": {"query": "a b", "operator": "and"}}},
    ])
)]
#[case::a_query(
    &[("objectType", "timestamp"), ("query", "a")],
    json!([{"query_string": {"query": "a", "fields": ["timestamp.name"]}}]),
    json!([{"exists": {"field": "timestamp"}}])
)]
#[case::times(
    &[("createdTimeMs", "5"), ("lastUpdatedTimeMs", "1..2")],
    json!([
        {"range": {"lastUpdatedTimeMs": {"gte": "1", "lte": "2"}}},
        {"term": {"createdTimeMs": "5"}},
    ]),
    Value::Null
)]
fn a_list_is_filtered(
    #[case] query: &[(&str, &str)],
    #[case] filters: Value,
    #[case] should: Value,
) {
    let search = search(query).unwrap();
    let query = &search["query"]["bool"];
    let mut expected = vec![json!({"term": {"tenant": "t"}})];
    expected.extend(filters.as_array().unwrap().iter().cloned());
    assert_eq!(query["filter"], json!(expected));
    assert_eq!(query["should"], should);
    let least = should.is_array().then_some(1);
    assert_eq!(query["minimum_should_match"], json!(least));
}

#[test]
fn a_name_is_looked_for_in_every_type() {
    let search = search(&[("name", "a")]).unwrap();
    let should = search["query"]["bool"]["should"].as_array().unwrap();
    assert_eq!(should.len(), types().count());
}

#[test]
fn only_objects_with_one_of_the_names_are_found() {
    let search = asked(&[]).unwrap().search("", &["User:a".to_owned()]);
    let filters = &search.unwrap()["query"]["bool"]["filter"];
    assert_eq!(filters[1], json!({"terms": {"access": ["User:a"]}}));
}

#[rstest]
#[case::a_field(&[("sortField", "x")], 406, "Field x not acceptable")]
#[case::an_order(
    &[("sortOrder", "x")],
    400,
    "No enum constant org.opensearch.search.sort.SortOrder.X"
)]
#[case::a_range(
    &[("createdTimeMs", "1..2..3")],
    406,
    "Invalid Range format 1..2..3, allowed format 'exact' or 'from..to'"
)]
fn a_list_that_cannot_be_made_is_refused(
    #[case] query: &[(&str, &str)],
    #[case] status: u16,
    #[case] reason: &str,
) {
    let error = search(query).unwrap_err();
    assert_eq!((error.status().as_u16(), error.reason()), (status, reason));
}

#[rstest]
#[case::the_least(&[("maxItems", "1"), ("fromIndex", "0")], None)]
#[case::none(&[("maxItems", "0")], Some("Validation Failed: 1: maxItems is not +ve;"))]
#[case::both(
    &[("maxItems", "-1"), ("fromIndex", "-1")],
    Some("Validation Failed: 1: fromIndex is -ve;2: maxItems is not +ve;")
)]
fn numbers_are_checked(#[case] query: &[(&str, &str)], #[case] expected: Option<&str>) {
    let error = asked(query).unwrap().validate().err();
    assert_eq!(
        error
            .map(OpenSearchError::from)
            .as_ref()
            .map(OpenSearchError::reason),
        expected
    );
}
