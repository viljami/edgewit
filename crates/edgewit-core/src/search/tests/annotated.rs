//! What hits say of the queries that found them.

use super::*;
use crate::search::query::Query;

/// The filter of an alias or a role neither shows in an explanation nor among the named queries.
#[rstest]
fn a_filter_is_not_explained(items: Items) {
    let body = json!({"explain": true, "size": 1, "query": {"match_all": {}}});
    let node = json_tree::parse(&body.to_string()).unwrap();
    let mut request = request::search(Some(&node), None, None).unwrap();
    let secret = Query::Term {
        field: "k".to_owned(),
        value: json!("a"),
        boost: 1.0,
    };
    request.filters.insert("items".to_owned(), secret);

    let found = search(&items.targets(), &request).unwrap();

    let explanation = &found.hits[0]["_explanation"];
    assert_eq!(explanation["value"], 1.0);
    assert!(!explanation.to_string().contains("k:a"), "{explanation}");
}

#[rstest]
fn hits_without_an_id_name_their_queries(items: Items) {
    let body = json!({
        "stored_fields": "_none_",
        "query": {"term": {"k": {"value": "a", "_name": "a"}}},
    });

    let found = items.search(&body).unwrap();

    assert!(!found.hits.is_empty());
    for hit in &found.hits {
        assert_eq!(hit["matched_queries"], json!(["a"]));
    }
}
