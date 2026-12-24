use rstest::rstest;
use serde_json::{Value, json};

use super::{Mask, in_use, source};
use crate::mapping::Mappings;

/// Masks `ssn` and everything under `card`, as `#` and its length.
#[derive(Debug)]
struct Hashes;

impl Mask for Hashes {
    fn masks(&self, path: &str) -> bool {
        let path = path.strip_suffix(".keyword").unwrap_or(path);
        path == "ssn" || path.starts_with("card.")
    }

    fn mask(&self, path: &str, value: &str) -> Option<String> {
        self.masks(path).then(|| format!("#{}", value.len()))
    }
}

#[test]
fn string_values_of_masked_fields_are_masked_at_any_depth() {
    let Value::Object(document) = json!({
        "name": "Jo",
        "ssn": "123-45-6789",
        "card": {"number": "4111", "expiry": 2028, "holders": ["Jo", "Al"]},
        "tags": ["ssn"],
    }) else {
        unreachable!()
    };
    assert_eq!(
        Value::Object(source(&Hashes, &Mappings::default(), document)),
        json!({
            "name": "Jo",
            "ssn": "#11",
            "card": {"number": "#4", "expiry": 2028, "holders": ["#2", "#2"]},
            "tags": ["ssn"],
        })
    );
}

/// An index with `ignore_conflicts` takes a document with an object where a masked value belongs.
#[test]
fn everything_in_a_masked_value_is_masked() {
    let properties = json!({"properties": {
        "ssn": {"type": "keyword"},
        "name": {"type": "keyword"},
    }});
    let mappings = Mappings::parse(&properties).unwrap();
    let ssn = json!([{"id": "123-45", "old": [{"id": "6789"}], "year": 1970}, "12"]);
    let masked = json!([{"id": "#6", "old": [{"id": "#4"}], "year": 1970}, "#2"]);
    let document = |ssn: Value| match json!({"name": {"first": "Jo"}, "ssn": ssn}) {
        Value::Object(document) => document,
        _ => unreachable!(),
    };

    let shown = source(&Hashes, &mappings, document(ssn));

    assert_eq!(shown, document(masked));
}

/// As in OpenSearch, an entry that names an object masks nothing in it.
#[rstest]
#[case::object(json!({"ssn": {"properties": {"id": {"type": "keyword"}}}}))]
#[case::unmapped(json!({}))]
fn an_object_is_not_masked_by_its_name(#[case] properties: Value) {
    let mappings = Mappings::parse(&json!({"properties": properties})).unwrap();
    let Value::Object(document) = json!({"ssn": {"id": "123-45"}}) else {
        unreachable!()
    };
    assert_eq!(source(&Hashes, &mappings, document.clone()), document);
}

#[test]
fn a_search_that_reads_only_unmasked_fields_is_allowed() {
    let body = json!({
        "query": {"term": {"ssn": "123-45-6789"}},
        "aggs": {"names": {"terms": {"field": "name"}}},
        "sort": ["name", {"_score": "desc"}],
        "fields": ["ssn"],
        "docvalue_fields": ["ssn"],
        "highlight": {"fields": {"ssn": {}}},
        "explain": false,
    });
    assert_eq!(in_use(&Hashes, &body), None);
}

#[test]
fn masked_fields_in_aggregations_sorts_and_collapse_are_found() {
    let cases = [
        (
            json!({"aggs": {"by": {"terms": {"field": "ssn.keyword"}}}}),
            "an aggregation on masked field [ssn.keyword]",
        ),
        (
            json!({"aggregations": {"a": {"terms": {"field": "name"}, "aggs": {"b": {"cardinality": {"field": "card.number"}}}}}}),
            "an aggregation on masked field [card.number]",
        ),
        (
            json!({"aggs": {"a": {"terms": {"script": {"source": "doc['ssn']"}}}}}),
            "an aggregation on a script",
        ),
        (
            json!({"sort": [{"ssn": "asc"}]}),
            "a sort on masked field [ssn]",
        ),
        (json!({"sort": "ssn"}), "a sort on masked field [ssn]"),
        (
            json!({"sort": [{"_geo_distance": {"unit": "km", "ssn": "1,2"}}]}),
            "a sort on masked field [ssn]",
        ),
        (
            json!({"sort": {"_geoDistance": {"ssn": [1, 2]}}}),
            "a sort on masked field [ssn]",
        ),
        (
            json!({"sort": {"_script": {"type": "string"}}}),
            "a sort on a script",
        ),
        (
            json!({"aggs": {"a": {"terms": {"field": "name"}, "aggs": {"b": {"top_hits": {"sort": [{"ssn": "asc"}]}}}}}}),
            "a sort of [top_hits] on masked field [ssn]",
        ),
        (
            json!({"query": {"bool": {"must": [{"nested": {"path": "card", "inner_hits": {"sort": "card.number"}}}]}}}),
            "a sort of [inner_hits] on masked field [card.number]",
        ),
        (
            json!({"query": {"fuzzy": {"ssn": "123-45-6780"}}, "explain": true}),
            "[explain]",
        ),
        (
            json!({"aggs": {"a": {"top_hits": {"explain": "true"}}}}),
            "[explain]",
        ),
        (
            json!({"collapse": {"field": "name", "inner_hits": [{"name": "a"}, {"name": "b", "sort": ["ssn"]}]}}),
            "a sort of [inner_hits] on masked field [ssn]",
        ),
        (
            json!({"collapse": {"field": "name", "inner_hits": [{"name": "a", "explain": true}]}}),
            "[explain]",
        ),
        (
            json!({"collapse": {"field": "ssn"}}),
            "collapsing on masked field [ssn]",
        ),
        (
            json!({"suggest": {"s": {"text": "x", "term": {"field": "ssn"}}}}),
            "a suggestion on masked field [ssn]",
        ),
        (
            json!({"query": {"bool": {"must": [{"function_score": {"random_score": {"seed": 1, "field": "ssn"}}}]}}}),
            "a score by masked field [ssn]",
        ),
        (
            json!({"query": {"function_score": {"functions": [{"gauss": {"card.place": {"origin": "1,1"}}}]}}}),
            "a score by masked field [card.place]",
        ),
        (
            json!({"script_fields": {"s": {"script": "1"}}}),
            "[script_fields]",
        ),
    ];
    for (body, found) in cases {
        assert_eq!(in_use(&Hashes, &body).as_deref(), Some(found), "{body}");
    }
}
