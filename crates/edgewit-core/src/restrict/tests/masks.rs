//! Scripts, groups, suggestions and explanations see the masks of a field, never the real values (ADR 0521).

use rstest::rstest;
use serde_json::{Value, json};

use super::{
    ids,
    masked::{buckets, named},
};

/// Each hit's id with what `of` gives.
fn each(hits: &[Value], of: impl Fn(&Value) -> Value) -> Value {
    hits.iter()
        .map(|hit| json!([hit["_id"], of(hit)]))
        .collect()
}

#[rstest]
#[case::value("doc['k'].size() == 0 ? '-' : doc['k'].value", json!(["x", "y", "y", "y", "-", "x"]))]
#[case::many("doc['k'].size()", json!([1, 1, 1, 1, 0, 1]))]
#[case::source("params._source.k instanceof List ? params._source.k[0] : params._source.k", json!(["x", "y", "y", "y", null, "x"]))]
#[case::another_field("doc['n'].value", json!([0, 1, 2, 3, 4, 5]))]
fn a_script_reads_masks(#[case] script: &str, #[case] expected: Value) {
    let (people, masked) = named();
    let body = json!({"sort": ["n"], "script_fields": {"s": {"script": script}}});

    let found = people.search_in("named", &body, masked);

    let shown: Value = found
        .hits
        .iter()
        .map(|hit| hit["fields"]["s"][0].clone())
        .collect();
    assert_eq!(shown, expected);
}

#[rstest]
#[case::mask("y", &["1", "2", "3"])]
#[case::real_value("ann", &[])]
fn a_script_finds_documents_by_their_masks(#[case] value: &str, #[case] expected: &[&str]) {
    let (people, masked) = named();
    let script = json!({"source": "doc['k'].contains(params.v)", "params": {"v": value}});
    let body = json!({"sort": ["n"], "query": {"script": {"script": script}}});

    let found = people.search_in("named", &body, masked);

    assert_eq!(ids(&found), expected);
}

#[test]
fn a_script_sorts_and_counts_by_masks() {
    let (people, masked) = named();
    let script = "doc['k'].size() == 0 ? 'z' : doc['k'].value";
    let body = json!({
        "sort": [{"_script": {"type": "string", "script": script}}, "n"],
        "aggs": {
            "a": {"terms": {"script": script}},
            "b": {"terms": {"field": "k", "script": "_value + '!'"}},
        },
    });

    let found = people.search_in("named", &body, masked);

    let sorted = each(&found.hits, |hit| hit["sort"][0].clone());
    let expected = json!([
        ["0", "x"],
        ["5", "x"],
        ["1", "y"],
        ["2", "y"],
        ["3", "y"],
        ["4", "z"]
    ]);
    assert_eq!(sorted, expected);
    let found = found.aggregations.unwrap();
    assert_eq!(buckets(&found["a"]), json!([["y", 3], ["x", 2], ["z", 1]]));
    assert_eq!(buckets(&found["b"]), json!([["y!", 3], ["x!", 2]]));
}

/// How often a word is in a field would tell which values there are.
#[rstest]
#[case::times("termFreq('t', 'ann')")]
#[case::in_all("totalTermFreq('t', 'ann')")]
#[case::words("sumTotalTermFreq('t')")]
#[case::keyword("termFreq('k', 'ann')")]
fn a_script_counts_no_words_of_a_masked_field(#[case] script: &str) {
    let (people, masked) = named();
    let body = json!({"query": {"script_score": {"query": {"match_all": {}}, "script": {"source": script}}}});
    let scores = |restriction| {
        let found = people.search_in("named", &body, restriction);
        let scores = found.hits.iter().map(|hit| hit["_score"].as_f64().unwrap());
        scores.fold(0.0, f64::max)
    };

    assert!(scores(masked) < 0.5);
    assert!(scores(super::Restriction::default()) > 0.5);
}

#[rstest]
#[case::date("doc['date'].value", "date")]
#[case::number("doc['o.m'].value", "o.m")]
#[case::words("doc['w'].size()", "w")]
fn a_script_reads_no_other_masked_field(#[case] script: &str, #[case] field: &str) {
    let (people, masked) = named();
    let body = json!({"script_fields": {"s": {"script": script}}});

    let error = people.try_search_in("named", &body, masked).unwrap_err();

    let expected = format!(
        "a script on masked field [{field}] is not supported by Edgewit yet for a user whose roles mask fields \
         (masked_fields) on [named]"
    );
    assert!(format!("{error:?}").contains(&expected), "{error:?}");
}

/// The query of a role reads real values, in a script too.
#[test]
fn the_script_of_a_role_reads_real_values() {
    let (people, masked) = named();
    let script = json!({"script": {"script": "doc['k'].contains('ann')"}});
    let node = crate::json_tree::parse(&script.to_string()).unwrap();
    let restriction = super::Restriction {
        query: Some(crate::search::query::parse(&node).unwrap()),
        ..masked
    };

    let found = people.search_in("named", &json!({"sort": ["n"]}), restriction);

    assert_eq!(ids(&found), ["1", "3"]);
}

#[test]
fn hits_collapse_by_their_masks() {
    let (people, masked) = named();
    let inner = json!({"name": "all", "sort": [{"k": "asc"}, {"n": "desc"}]});
    let body = json!({"sort": ["n"], "collapse": {"field": "k", "inner_hits": inner}});

    let found = people.search_in("named", &body, masked);

    let shown = each(&found.hits, |hit| {
        let inner = hit["inner_hits"]["all"]["hits"]["hits"].as_array().unwrap();
        json!([
            hit["fields"]["k"][0],
            each(inner, |hit| hit["sort"][0].clone())
        ])
    });
    let expected = json!([
        ["0", ["x", [["5", "x"], ["0", "x"]]]],
        ["1", ["y", [["3", "y"], ["2", "y"], ["1", "y"]]]],
        ["4", [null, [["4", null]]]],
    ]);
    assert_eq!(shown, expected);
}

#[rstest]
#[case::terms(json!({"terms": {"field": "k"}}), json!([["y", ["1", "2", "3"]], ["x", ["0", "5"]]]))]
#[case::missing(json!({"terms": {"field": "k", "missing": "x"}}), json!([["x", ["0", "4", "5"]], ["y", ["1", "2", "3"]]]))]
#[case::significant(
    json!({"significant_terms": {"field": "k", "min_doc_count": 1}}),
    json!([["y", ["1", "2", "3"]], ["x", ["0", "5"]]])
)]
fn the_hits_of_a_bucket_have_its_mask(#[case] aggregation: Value, #[case] expected: Value) {
    let (people, masked) = named();
    let mut aggregation = aggregation;
    aggregation["aggs"] = json!({"h": {"top_hits": {"sort": ["n"]}}});
    let body = json!({"size": 0, "aggs": {"a": aggregation}});

    let found = people.search_in("named", &body, masked);

    let found = found.aggregations.unwrap();
    let buckets = found["a"]["buckets"].as_array().unwrap().iter();
    let shown: Value = buckets
        .map(|bucket| {
            let hits = bucket["h"]["hits"]["hits"].as_array().unwrap();
            let ids: Vec<&Value> = hits.iter().map(|hit| &hit["_id"]).collect();
            json!([bucket["key"], ids])
        })
        .collect();
    assert_eq!(shown, expected);
}

/// The same for the objects of a `nested` field, whose masks are made once.
#[test]
fn objects_are_counted_and_sorted_by_their_masks() {
    let (people, masked) = named();
    let hits = json!({"top_hits": {"sort": ["in.k", "in.n"], "size": 2}});
    let terms = json!({"terms": {"field": "in.k"}, "aggs": {"h": hits}});
    let inner = json!({"sort": ["in.k"]});
    let body = json!({
        "size": 2, "sort": ["n"],
        "query": {"nested": {"path": "in", "query": {"match_all": {}}, "inner_hits": inner}},
        "aggs": {"o": {"nested": {"path": "in"}, "aggs": {"a": terms}}},
    });

    let found = people.search_in("named", &body, masked);

    let sorts = each(&found.hits, |hit| {
        let inner = hit["inner_hits"]["in"]["hits"]["hits"].as_array().unwrap();
        inner.iter().map(|hit| hit["sort"][0].clone()).collect()
    });
    assert_eq!(sorts, json!([["0", ["x", "x"]], ["1", ["x", "y"]]]));
    let found = &found.aggregations.unwrap()["o"]["a"];
    assert_eq!(buckets(found), json!([["x", 8], ["y", 3]]));
    let hits = &found["buckets"][1]["h"]["hits"];
    assert_eq!(hits["total"]["value"], 3);
    assert_eq!(hits["hits"][0]["_source"], json!({"k": "y", "n": 1}));
}

/// No document has a mask, so the background counts none, as in OpenSearch.
#[test]
fn significant_masks_have_no_background() {
    let (people, masked) = named();
    let significant = |kind: &str, field: &str| json!({kind: {"field": field, "min_doc_count": 1}});
    let body = json!({"size": 0, "query": {"range": {"n": {"lt": 3}}}, "aggs": {
        "k": significant("significant_terms", "k"), "t": significant("significant_text", "t"),
    }});

    let found = people
        .search_in("named", &body, masked)
        .aggregations
        .unwrap();

    for name in ["k", "t"] {
        let buckets = found[name]["buckets"].as_array().unwrap().iter();
        let buckets: Value = buckets
            .map(|bucket| json!([bucket["key"], bucket["doc_count"], bucket["bg_count"]]))
            .collect();
        assert_eq!(buckets, json!([["y", 2, 0], ["x", 1, 0]]), "{name}");
    }
}

#[rstest]
#[case::term(json!({"term": {"field": "t"}}))]
#[case::phrase(json!({"phrase": {"field": "t"}}))]
#[case::generator(json!({"phrase": {"field": "t.raw", "direct_generator": [{"field": "t", "suggest_mode": "always"}]}}))]
fn a_masked_field_has_nothing_to_suggest(#[case] suggester: Value) {
    let (people, masked) = named();
    let mut body = json!({"suggest": {"s": {"text": "anm"}}});
    let (kind, options) = suggester.as_object().unwrap().iter().next().unwrap();
    body["suggest"]["s"][kind] = options.clone();

    let found = people.search_in("named", &body, masked);

    let found = serde_json::to_value(&found.suggest).unwrap();
    assert_eq!(found["s"][0]["options"], json!([]), "{found}");
    assert_eq!(found["s"][0]["text"], "anm");
}

/// An explanation tells of a masked field what a search does: that it has no such value.
#[test]
fn an_explanation_knows_no_masked_field() {
    let (people, masked) = named();
    let query = json!({"bool": {"should": [{"term": {"k": "ann"}}, {"term": {"n": 1}}]}});
    let body = json!({"explain": true, "query": query});

    let found = people.search_in("named", &body, masked);

    assert_eq!(ids(&found), ["1"]);
    let explained = found.hits[0]["_explanation"].to_string();
    assert!(!explained.contains("ann"), "{explained}");
}
