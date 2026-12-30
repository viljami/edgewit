//! Which lookups of a `terms` query are read, and what becomes of their values. The errors are in the compat tests
//! (`terms_lookup.rs`).

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    error::ErrorKind,
    json_tree,
    search::{
        query::{self, Query},
        shape_query::indexed::{fill, may_be_in, places},
        terms_lookup::{Lookup, Of},
    },
};

fn parsed(text: &str) -> Result<Query, crate::error::IndexError> {
    query::parse(&json_tree::parse(text).unwrap())
}

/// `terms` for `k` with the lookup `params`.
fn terms(params: &Value) -> String {
    json!({"terms": {"k": params}}).to_string()
}

fn lookup(of: Of) -> Lookup {
    Lookup {
        index: "i".to_owned(),
        path: "p".to_owned(),
        routing: None,
        is_stored: false,
        of,
    }
}

#[test]
fn a_lookup_names_a_document_or_a_query() {
    let by_id = terms(&json!({"index": "i", "path": "p", "id": "1", "store": true}));
    let query = json!({"terms": {"a": {"index": "j", "path": "q", "id": "2"}}});
    let by_query = terms(&json!({"index": "i", "path": "p", "query": query}));
    let stored = Lookup {
        is_stored: true,
        ..lookup(Of::Id("1".to_owned()))
    };
    for (request, expected) in [(by_id, stored), (by_query, lookup(Of::Query(query)))] {
        let found = places(&request);
        assert_eq!(found.len(), 1, "{request}");
        assert_eq!(found[0].values(), Some(&expected));
    }
}

/// Nothing is read for the `terms` of an aggregation and for a query that is refused anyway.
#[rstest]
#[case::values(json!(["a"]))]
#[case::no_params(json!({}))]
#[case::order(json!({"_key": "asc", "path": "p"}))]
#[case::no_id(json!({"index": "i", "path": "p"}))]
#[case::unknown_param(json!({"index": "i", "path": "p", "id": "1", "x": 1}))]
#[case::unknown_query(json!({"index": "i", "path": "p", "query": {"x": {}}}))]
fn nothing_else_is_a_lookup(#[case] params: Value) {
    assert_eq!(places(&terms(&params)), []);
}

#[test]
fn queries_below_the_terms_of_an_aggregation_are_looked_at() {
    let lookup = json!({"index": "i", "path": "p", "id": "1"});
    let inner = json!({"terms": {"x": {"y": {"terms": {"k": lookup}}}}});
    assert_eq!(places(&inner.to_string()).len(), 1);
}

#[rstest]
#[case::lookup(r#"{"terms": {"k": {"path": 1}}}"#, true)]
#[case::values(r#"{"terms": {"k": [1]}}"#, false)]
#[case::path(r#"{"nested": {"path": "terme"}}"#, false)]
fn most_requests_are_not_parsed(#[case] body: &str, #[case] expected: bool) {
    assert_eq!(may_be_in(body.as_bytes()), expected);
}

#[rstest]
#[case::values(json!(["a", 1]), Query::Terms { field: "k".to_owned(), values: vec![json!("a"), json!(1)], boost: 2.0 })]
#[case::none(json!([]), Query::MatchNone)]
fn the_values_become_those_of_the_query(#[case] values: Value, #[case] expected: Query) {
    let lookup = json!({"index": "i", "path": "p", "id": "1"});
    let request = json!({"terms": {"k": lookup, "boost": 2}}).to_string();
    let place = places(&request).remove(0);
    assert_eq!(
        parsed(&fill(&request, &[(place, Ok(values))])),
        Ok(expected)
    );
}

#[rstest]
#[case(ErrorKind::IndexNotFoundException)]
#[case(ErrorKind::IndexClosedException)]
#[case(ErrorKind::ActionRequestValidationException)]
#[case(ErrorKind::IllegalArgumentException)]
fn the_error_of_the_read_is_that_of_the_query(#[case] kind: ErrorKind) {
    let request = terms(&json!({"index": "i", "path": "p", "id": "1"}));
    let place = places(&request).remove(0);
    let why = crate::error::IndexError::of(kind, "why");
    let filled = fill(&request, &[(place, Err(why))]);
    // No parser around the query wraps it.
    for query in [
        filled.clone(),
        format!("{{\"bool\": {{\"filter\": {filled}}}}}"),
    ] {
        let error = parsed(&query).unwrap_err();
        assert_eq!((error.kind, error.reason.as_str()), (kind, "why"));
    }
}

/// Such as one in a saved query, also below another.
#[test]
fn a_lookup_that_nobody_read_is_refused() {
    let inner = json!({"terms": {"a": {"index": "j", "path": "q", "id": "2"}}});
    for params in [
        json!({"index": "i", "path": "p", "id": "1"}),
        json!({"index": "i", "path": "p", "query": inner}),
    ] {
        let error = parsed(&terms(&params)).unwrap_err();
        assert_eq!(
            error.reason,
            "[terms] with values from a document is not supported here by Edgewit"
        );
    }
}

/// A stored field with a bitmap is one, and a text in the `_source` is a value like any other.
#[rstest]
#[case::stored(json!(true), json!(["AAEC"]), Ok(Some(vec![0, 1, 2])))]
#[case::stored_as_a_text(json!("true"), json!(["AAEC"]), Ok(Some(vec![0, 1, 2])))]
#[case::in_the_source(json!(false), json!(["AAEC"]), Ok(None))]
#[case::no_values(json!(true), json!([]), Ok(None))]
#[case::two(json!(true), json!(["AAEC", "AAEC"]), Err("Invalid value for bitmap type: Expected a single base64 encoded serialized bitmap."))]
#[case::no_base64(json!(true), json!(["%"]), Err("Input byte[] should at least have 2 bytes for base64 bytes"))]
fn a_document_has_a_bitmap(
    #[case] store: Value,
    #[case] values: Value,
    #[case] expected: Result<Option<Vec<u8>>, &str>,
) {
    let lookup = json!({"index": "i", "path": "p", "id": "1", "store": store});
    let request = json!({"terms": {"k": lookup, "value_type": "bitmap"}}).to_string();
    let place = places(&request).remove(0);
    let found = parsed(&fill(&request, &[(place, Ok(values))]));

    match expected {
        Err(why) => assert_eq!(found.unwrap_err().reason, why),
        Ok(Some(bytes)) => assert!(
            matches!(&found, Ok(Query::InBitmap(query)) if *query.bytes.0 == *bytes),
            "{found:?}"
        ),
        Ok(None) => assert!(
            matches!(found, Ok(Query::Terms { .. } | Query::MatchNone)),
            "{found:?}"
        ),
    }
}

#[rstest]
#[case::list("l", json!(["a", 1]))]
#[case::objects("o.p", json!([1, 2, 3]))]
#[case::name_with_a_dot("x.y", json!([true]))]
#[case::object("o", json!([]))]
#[case::below_a_value("l.x", json!([]))]
#[case::missing("z", json!([]))]
fn values_are_those_at_the_path(#[case] path: &str, #[case] expected: Value) {
    let source = json!({"l": ["a", null, 1], "o": [{"p": 1}, {"p": [2, [3]]}], "x.y": true});
    let lookup = Lookup {
        path: path.to_owned(),
        ..lookup(Of::Id("1".to_owned()))
    };
    assert_eq!(
        json!(lookup.values_in(&json!({"_source": source}))),
        expected
    );
    assert_eq!(json!(lookup.values_in(&json!({"found": false}))), json!([]));
}

#[test]
fn the_default_type_of_a_value_is_no_change() {
    let query = json!({"terms": {"k": ["x"], "value_type": "default"}}).to_string();
    let plain = json!({"terms": {"k": ["x"]}}).to_string();
    assert_eq!(parsed(&query), parsed(&plain));
}

#[rstest]
#[case::null(json!(null), "[terms] unknown token [VALUE_NULL] after [k]")]
#[case::nothing(json!({}), "Required [index, path]")]
#[case::no_index(json!({"id": "1", "path": "p"}), "Required [index]")]
#[case::no_path(json!({"id": "1", "index": "i"}), "Required [path]")]
#[case::store(json!({"id": "1", "index": "i", "path": "p", "store": "x"}), "[1:56] [terms_lookup] failed to parse field [store]")]
#[case::number_for_store(json!({"id": "1", "index": "i", "path": "p", "store": 1}), "[1:56] [terms_lookup] store doesn't support values of type: VALUE_NUMBER")]
fn a_lookup_that_cannot_be_read_is_refused(#[case] params: Value, #[case] why: &str) {
    assert_eq!(parsed(&terms(&params)).unwrap_err().reason, why);
}
