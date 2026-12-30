use rstest::rstest;
use serde_json::{Value, json};

use super::{Mask, in_use, source, unmasked};
use crate::mapping::Mappings;

/// Masks `ssn` and everything under `card`, as `#` and its length.
#[derive(Debug)]
struct Hashes;

impl Mask for Hashes {
    fn masks(&self, path: &str) -> bool {
        let path = path.strip_suffix(".keyword").unwrap_or(path);
        path == "ssn" || path.starts_with("card.")
    }

    fn masks_in(&self, path: &str) -> bool {
        path == "card"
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

/// `ssn` and `card.number` as keywords, `card.note` as text.
fn mappings() -> Mappings {
    let keyword = json!({"type": "keyword"});
    let card = json!({"number": keyword, "expiry": {"type": "integer"}, "note": {"type": "text"},
        "place": {"type": "geo_point"}, "more": {"type": "flat_object"}});
    let properties = json!({"name": keyword, "ssn": keyword, "card": {"properties": card}});
    Mappings::parse(&json!({"properties": properties})).unwrap()
}

/// What these read is masked first.
#[rstest]
#[case::terms(json!({"aggs": {"a": {"terms": {"field": "ssn"}}}}))]
#[case::inside(json!({"aggs": {"a": {"terms": {"field": "ssn"}, "aggs": {"b": {"cardinality": {"field": "card.number"}}}}}}))]
#[case::count(json!({"aggs": {"a": {"value_count": {"field": "ssn"}}}}))]
#[case::missing(json!({"aggs": {"a": {"missing": {"field": "ssn"}}}}))]
#[case::rare(json!({"aggregations": {"a": {"rare_terms": {"field": "ssn"}}}}))]
#[case::pages(json!({"aggs": {"a": {"composite": {"sources": [{"s": {"terms": {"field": "ssn"}}}]}}}}))]
#[case::multi(json!({"aggs": {"a": {"multi_terms": {"terms": [{"field": "ssn"}, {"field": "name"}]}}}}))]
#[case::sort(json!({"sort": [{"ssn": "asc"}, "card.number"]}))]
#[case::top_hits(json!({"aggs": {"a": {"terms": {"field": "name"}, "aggs": {"b": {"top_hits": {"sort": ["ssn"]}}}}}}))]
#[case::another_index_has_it(json!({"aggs": {"a": {"terms": {"field": "ssn.keyword"}}}, "sort": ["ssn.keyword"]}))]
#[case::a_note(json!({"aggs": {"a": {"terms": {"field": "name"}, "meta": {"field": "ssn"}}}}))]
fn masked_keywords_are_counted_and_sorted_by(#[case] body: Value) {
    assert_eq!(in_use(&Hashes, Some(&mappings()), &body), None);
}

#[rstest]
#[case::aggregation(json!({"aggs": {"a": {"terms": {"field": "ssn"}}}}), "an aggregation on masked field [ssn]")]
#[case::sort(json!({"sort": ["ssn"]}), "a sort on masked field [ssn]")]
fn where_a_node_masks_no_indexed_values_nothing_reads_them(
    #[case] body: Value,
    #[case] found: &str,
) {
    assert_eq!(in_use(&Hashes, None, &body).as_deref(), Some(found));
    let other = json!({"aggs": {"a": {"terms": {"field": "name"}}}, "sort": ["name"]});
    assert_eq!(in_use(&Hashes, None, &other), None);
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
    assert_eq!(in_use(&Hashes, Some(&mappings()), &body), None);
}

#[test]
fn what_reads_the_real_values_is_found() {
    let cases = [
        (
            json!({"aggs": {"by": {"significant_terms": {"field": "ssn"}}}}),
            "an aggregation on masked field [ssn]",
        ),
        (
            json!({"aggregations": {"a": {"terms": {"field": "name"}, "aggs": {"b": {"cardinality": {"field": "card.expiry"}}}}}}),
            "an aggregation on masked field [card.expiry]",
        ),
        (
            json!({"aggs": {"a": {"terms": {"field": "card.note"}}}}),
            "an aggregation on masked field [card.note]",
        ),
        (
            json!({"aggs": {"a": {"terms": {"field": "card.more.deep"}}}}),
            "an aggregation on masked field [card.more.deep]",
        ),
        (
            json!({"aggs": {"a": {"terms": {"field": "ssn"}, "aggs": {"b": {"filter": {"match_all": {}}, "aggs": {"c": {"top_hits": {}}}}}}}}),
            "[top_hits] in the buckets of masked field [ssn]",
        ),
        (
            json!({"aggs": {"a": {"terms": {"script": {"source": "doc['ssn']"}}}}}),
            "an aggregation on a script",
        ),
        (
            json!({"sort": [{"card.expiry": "asc"}]}),
            "a sort on masked field [card.expiry]",
        ),
        (
            json!({"sort": "card.more.deep"}),
            "a sort on masked field [card.more.deep]",
        ),
        (
            json!({"sort": [{"_geo_distance": {"unit": "km", "card.place": "1,2"}}]}),
            "a sort on masked field [card.place]",
        ),
        (
            json!({"sort": {"_geoDistance": {"card.place": [1, 2]}}}),
            "a sort on masked field [card.place]",
        ),
        (
            json!({"sort": {"_script": {"type": "string"}}}),
            "a sort on a script",
        ),
        (
            json!({"aggs": {"a": {"terms": {"field": "name"}, "aggs": {"b": {"top_hits": {"sort": [{"card.expiry": "asc"}]}}}}}}),
            "a sort of [top_hits] on masked field [card.expiry]",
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
        assert_eq!(
            in_use(&Hashes, Some(&mappings()), &body).as_deref(),
            Some(found),
            "{body}"
        );
    }
}

#[test]
fn queries_see_what_has_no_mask() {
    let keyword = json!({"type": "keyword"});
    let flat = json!({"type": "flat_object"});
    let all = json!({"properties": {
        "card": {"properties": {"number": keyword}}, "name": keyword, "other": flat,
        "ssn": {"type": "text", "fields": {"keyword": keyword, "raw": keyword}},
    }});
    let left = json!({"properties": {
        "card": {"properties": {}}, "name": keyword, "other": flat,
        "ssn": {"properties": {"raw": keyword}},
    }});

    let seen = unmasked(&Hashes, &Mappings::parse(&all).unwrap());

    let left = Mappings::parse(&left).unwrap();
    assert_eq!(seen.properties, left.properties);
}

#[test]
fn every_field_of_a_list_is_looked_at() {
    let terms = json!([{"field": "name"}, {"field": "card.expiry"}]);
    let body = json!({"aggs": {"a": {"multi_terms": {"terms": terms}}}});
    let found = in_use(&Hashes, Some(&mappings()), &body);
    let expected = "an aggregation on masked field [card.expiry]";
    assert_eq!(found.as_deref(), Some(expected));
}

#[test]
fn a_script_may_read_anything() {
    let cases = [
        (
            json!({"query": {"bool": {"filter": {"script": {"script": "true"}}}}}),
            "a script",
        ),
        (
            json!({"query": {"script_score": {"query": {}, "script": {"source": "1"}}}}),
            "a script",
        ),
        (
            json!({"query": {"function_score": {"script_score": {"script": {"source": "1", "lang": "painless"}}}}}),
            "a script",
        ),
        (
            json!({"query": {"terms_set": {"name": {"terms": ["a"], "minimum_should_match_script": {"source": "1"}}}}}),
            "a script",
        ),
        (
            json!({"aggs": {"a": {"filter": {"script": {"script": {"id": "s"}}}}}}),
            "an aggregation on a script",
        ),
    ];
    for (body, found) in cases {
        let used = in_use(&Hashes, Some(&mappings()), &body);
        assert_eq!(used.as_deref(), Some(found), "{body}");
    }
}

/// The scripts of k-NN read a vector, which has no mask.
#[test]
fn a_score_by_vectors_is_no_script() {
    let script = json!({"source": "knn_score", "lang": "knn", "params": {"field": "v"}});
    let body = json!({"query": {"script_score": {"query": {}, "script": script}}});

    assert_eq!(in_use(&Hashes, Some(&mappings()), &body), None);
}
