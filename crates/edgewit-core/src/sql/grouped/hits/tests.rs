use serde_json::json;

use super::Hits;
use crate::sql::{
    expression::{Context, Dialect},
    filter::filter,
    grouped::{
        Grouping,
        tests::{mappings, sources},
    },
    parser::select_of,
};

#[test]
fn the_search_finds_the_hits_that_the_index_can_tell() {
    let select = select_of(
        "SELECT max(n) FILTER(WHERE b) FROM a WHERE k = 'a' AND abs(n) > 1 GROUP BY upper(k), k",
    );
    let (mappings, context) = (mappings(), Context::new(Dialect::Sql));
    let grouping = Grouping::of_index(&select, &mappings, Dialect::Sql)
        .unwrap_or_else(|error| panic!("{error:?}"));
    let filter = filter(select.filter.as_ref(), &mappings, &context)
        .unwrap_or_else(|error| panic!("{error:?}"));

    let (hits, body) = Hits::new(&grouping, filter, &mappings).unwrap();

    assert_eq!(
        body,
        json!({"query": {"term": {"k": "a"}}, "sort": ["_doc"]})
    );
    let names: Vec<&str> = hits
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect();
    assert_eq!(names, ["b", "k", "n"]);
    let mut groups = crate::sql::grouped::Groups::default();
    let added = hits.add(&grouping, &mut groups, (&sources()[..3], &context));
    // The first is left out by `abs(n) > 1`; the query is not the hits' to check.
    assert_eq!(added, Ok(()));
    assert_eq!(
        grouping.rows(groups, &context),
        Ok(vec![vec![json!(3)], vec![json!(null)]])
    );
}
