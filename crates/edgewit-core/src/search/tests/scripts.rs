//! Scripts in searches (ADR 0488) without a node around them. The compat tests (`script_search*.rs`) compare the answers
//! with those of OpenSearch.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, items, open};
use crate::{error::IndexError, mapping::Mappings};

/// Documents with objects: "1" has two, "2" one, "3" none.
#[fixture]
fn orders() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"},
        "l": {"type": "nested", "properties": {
            "n": {"type": "long"}, "c": {"type": "keyword"},
        }},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, objects) in [
        ("1", json!([{"n": 1, "c": "x"}, {"n": 5, "c": "y"}])),
        ("2", json!({"n": 3, "c": "z"})),
        ("3", json!([])),
    ] {
        items.put(id, &json!({"k": id, "l": objects}));
    }
    items.engine.refresh("items").unwrap();
    items
}

/// The first cause of `error`.
fn root(error: &IndexError) -> String {
    let mut error = error.clone();
    while let Some(cause) = error.detail.as_ref().and_then(|detail| {
        let cause = detail.caused_by.clone();
        cause.or_else(|| detail.cause.clone())
    }) {
        error = cause;
    }
    error.reason
}

/// The hits as `[id, what `of` names]`.
fn hits(found: &Items, body: &Value, of: &str) -> Value {
    let hits = found.search(body).unwrap().hits;
    hits.iter()
        .map(|hit| json!([hit["_id"], hit[of]]))
        .collect()
}

fn script(source: &str) -> Value {
    json!({"script": {"script": source}})
}

#[rstest]
#[case::value("doc['k'].size() > 0 && doc['k'].value == 'a'", &["1", "4"])]
#[case::several("doc['n'].size() == 2", &["3"])]
#[case::sorted("doc['n'].length > 0 && doc['n'][0] < 2", &["2"])]
#[case::date("doc['at'].size() > 0 && doc['at'].value.getMonthValue() == 2", &["2"])]
#[case::truth("doc.flag.size() > 0 && doc.flag.value", &["1", "5"])]
#[case::id("doc['_id'].value == '4'", &["4"])]
#[case::never("false", &[])]
fn a_script_chooses_documents(items: Items, #[case] source: &str, #[case] expected: &[&str]) {
    let alone = json!({"query": script(source), "sort": "_id"});
    let not = json!({"query": {"bool": {"must_not": script(source)}}, "sort": "_id"});
    let among = json!({"sort": "_id", "query": {"bool": {
        "filter": [{"ids": {"values": ["2", "4"]}}, script(source)]
    }}});

    assert_eq!(items.ids(&alone), expected);
    let others = ["1", "2", "3", "4", "5"];
    let others = others.into_iter().filter(|id| !expected.contains(id));
    assert_eq!(items.ids(&not), others.collect::<Vec<_>>());
    let of_two = ["2", "4"].into_iter().filter(|id| expected.contains(id));
    assert_eq!(items.ids(&among), of_two.collect::<Vec<_>>());
}

/// A clause that leaves a document out keeps the script from failing on it.
#[rstest]
fn a_script_runs_only_on_what_the_filters_leave(items: Items) {
    let source = "doc['n'].value > 1";
    let body = |filter: Value| json!({"query": {"bool": {"filter": [script(source), filter]}}, "sort": "_id"});

    let with_n = items.ids(&body(json!({"exists": {"field": "n"}})));
    let all = items.search(&body(json!({"match_all": {}}))).unwrap_err();

    assert_eq!(with_n, ["1", "3"]);
    assert_eq!(
        root(&all),
        "A document doesn't have a value for a field! Use doc[<field>].size()==0 to check if a document is missing a field!"
    );
}

#[rstest]
#[case::alone(json!({"script_score": {
    "query": {"exists": {"field": "n"}}, "script": {"source": "doc['n'].value * params.by", "params": {"by": 2}}
}}), json!([["1", 6.0], ["3", 4.0], ["2", 2.0]]))]
#[case::boosted(json!({"script_score": {
    "query": {"ids": {"values": ["1"]}}, "script": {"source": "_score + 1"}, "boost": 3
}}), json!([["1", 6.0]]))]
#[case::at_least(json!({"script_score": {
    "query": {"exists": {"field": "n"}}, "script": {"source": "doc['n'].value"}, "min_score": 2
}}), json!([["1", 3.0], ["3", 2.0]]))]
#[case::function(json!({"function_score": {
    "query": {"exists": {"field": "n"}}, "boost_mode": "replace",
    "script_score": {"script": {"source": "10 - doc['n'].value"}}
}}), json!([["2", 9.0], ["3", 8.0], ["1", 7.0]]))]
#[case::enough_terms(json!({"terms_set": {"k": {
    "terms": ["a", "b"], "minimum_should_match_script": {"source": "Math.min(params.num_terms, 1)"}, "boost": 0
}}}), json!([["1", 0.0], ["2", 0.0], ["4", 0.0]]))]
fn a_script_scores(items: Items, #[case] query: Value, #[case] expected: Value) {
    let body = json!({"query": query, "sort": ["_score", "_id"], "track_scores": true});

    assert_eq!(hits(&items, &body, "_score"), expected);
}

#[rstest]
#[case::negative("-1", true)]
#[case::no_number("0.0 / 0", true)]
#[case::endless("1.0 / 0", false)]
fn a_score_is_a_number_from_zero_on(items: Items, #[case] source: &str, #[case] is_refused: bool) {
    let body = json!({"query": {"script_score": {
        "query": {"match_all": {}}, "script": {"source": source}
    }}});

    let found = items.search(&body);

    assert_eq!(found.is_err(), is_refused);
    if let Err(error) = found {
        let reason = root(&error);
        assert!(
            reason.starts_with("script_score script returned an invalid score ["),
            "{reason}"
        );
    }
}

#[rstest]
#[case::number("number", "doc['n'].size()", json!([["1", [1.0]], ["2", [1.0]], ["3", [2.0]], ["4", [0.0]], ["5", [0.0]]]))]
#[case::text("string", "doc['k'].size() == 0 ? '' : doc['k'].value", json!([["1", ["a"]], ["2", ["b"]], ["3", ["c"]], ["4", ["a"]], ["5", [""]]]))]
#[case::score("number", "_score * 2", json!([["1", [2.0]], ["2", [2.0]], ["3", [2.0]], ["4", [2.0]], ["5", [2.0]]]))]
fn a_script_sorts(items: Items, #[case] kind: &str, #[case] source: &str, #[case] expected: Value) {
    let sort = |order: &str| json!({"sort": [{"_script": {"type": kind, "script": source, "order": order}}, {"_id": "asc"}]});

    let up = hits(&items, &sort("asc"), "sort");
    let down = hits(&items, &sort("desc"), "sort");

    let mut keys = expected.as_array().unwrap().clone();
    let key = |hit: &Value| match &hit[1][0] {
        Value::String(text) => (text.clone(), 0.0),
        number => (String::new(), number.as_f64().unwrap()),
    };
    let first = |up: &Value| {
        let hits = up.as_array().unwrap().iter();
        hits.map(|hit| json!([hit[0], [hit[1][0]]]))
            .collect::<Vec<_>>()
    };
    keys.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
    assert_eq!(first(&up), keys);
    keys.sort_by(|a, b| key(b).partial_cmp(&key(a)).unwrap());
    assert_eq!(first(&down), keys);
}

/// The script runs on each object. A document without one comes last.
#[rstest]
#[case::least(json!({}), json!([["1", [1.0]], ["2", [3.0]], ["3", [f64::MAX]]]))]
#[case::most(json!({"mode": "max"}), json!([["2", [3.0]], ["1", [5.0]], ["3", [f64::MAX]]]))]
#[case::sum(json!({"mode": "sum"}), json!([["2", [3.0]], ["1", [6.0]], ["3", [f64::MAX]]]))]
#[case::some(json!({"nested": {"path": "l", "filter": {"term": {"l.c": "y"}}}}), json!([["1", [5.0]], ["2", [f64::MAX]], ["3", [f64::MAX]]]))]
fn a_script_sorts_by_objects(orders: Items, #[case] how: Value, #[case] expected: Value) {
    let mut sort = json!({
        "type": "number", "script": "doc['l.n'].value", "nested": {"path": "l"}
    });
    for (name, value) in how.as_object().unwrap() {
        sort[name] = value.clone();
    }

    let found = hits(&orders, &json!({"sort": {"_script": sort}}), "sort");

    assert_eq!(found, expected);
}

#[rstest]
#[case::inside(json!({"nested": {"path": "l", "query": script("doc['l.n'].value > 2")}}), &["1", "2"])]
#[case::outside(script("doc['l.n'].size() == 0"), &["1", "2", "3"])]
#[case::scored(json!({"nested": {"path": "l", "min_score": 4, "query": {"script_score": {
    "query": {"match_all": {}}, "script": {"source": "doc['l.n'].value"}, "min_score": 4
}}}}), &["1"])]
fn a_script_runs_on_objects(orders: Items, #[case] query: Value, #[case] expected: &[&str]) {
    let mut query = query;
    if let Some(nested) = query.get_mut("nested").and_then(Value::as_object_mut) {
        nested.remove("min_score");
    }

    assert_eq!(orders.ids(&json!({"query": query, "sort": "k"})), expected);
}

/// Inner hits may show, and be sorted by, what scripts give for the objects.
#[rstest]
fn inner_hits_have_scripts(orders: Items) {
    let inner = json!({
        "sort": {"_script": {"type": "number", "script": "-doc['l.n'].value"}},
        "script_fields": {"twice": {"script": "doc['l.n'].value * 2"}},
    });
    let body = json!({"query": {"nested": {
        "path": "l", "query": {"exists": {"field": "l.c"}}, "inner_hits": inner
    }}, "sort": "k"});

    let found = orders.search(&body).unwrap().hits;

    let inner = found[0]["inner_hits"]["l"]["hits"]["hits"]
        .as_array()
        .unwrap();
    let shown: Value = inner
        .iter()
        .map(|hit| json!([hit["sort"], hit["fields"]]))
        .collect();
    assert_eq!(
        shown,
        json!([[[-5.0], {"twice": [10]}], [[-1.0], {"twice": [2]}]])
    );
}

#[rstest]
#[case::number("doc['n'].value", json!([3]))]
#[case::list("doc['n']", json!([3]))]
#[case::date("doc['at'].value", json!(["2024-01-01T00:00:00.000Z"]))]
#[case::source("params._source.t.length()", json!([13]))]
#[case::map("['a': doc['k'].value]", json!([{"a": "a"}]))]
#[case::nothing("null", json!([null]))]
#[case::params("params.a + 1", json!([2]))]
fn a_script_gives_a_field(items: Items, #[case] source: &str, #[case] expected: Value) {
    let field = json!({"script": {"source": source, "params": {"a": 1}}});
    let body = json!({"query": {"ids": {"values": ["1"]}}, "script_fields": {"f": field}});

    let found = items.search(&body).unwrap().hits;

    assert_eq!(found[0]["fields"]["f"], expected);
    assert_eq!(found[0].get("_source"), None);
}

#[rstest]
#[case::unknown_field("doc['zz'].value", "No field found for [zz] in mapping")]
#[case::text("doc['t'].value", "Text fields are not optimised")]
#[case::count(
    "doc['_doc_count']",
    "Fielddata is not supported on field [_doc_count] of type [_doc_count]"
)]
#[case::source(
    "doc['_source']",
    "Fielddata is not supported on field [_source] of type [_source]"
)]
#[case::beyond("doc['n'].get(3)", "Index 3 out of bounds for length 1")]
#[case::change("doc['n'].add(1)", "doc values are unmodifiable")]
#[case::compiles("zz", "cannot resolve symbol [zz]")]
fn what_a_field_cannot_be_is_told(items: Items, #[case] source: &str, #[case] reason: &str) {
    let ids = json!({"ids": {"values": ["1"]}});
    let body = json!({"query": ids, "script_fields": {"f": {"script": source}}});

    let error = root(&items.search(&body).unwrap_err());

    assert!(error.starts_with(reason), "{error}");
}

/// A document that a script fails on ends the search, wherever the script is.
#[rstest]
#[case::filter(json!({"query": script("doc['n'].value > 0")}))]
#[case::score(json!({"query": {"script_score": {"query": {"match_all": {}}, "script": {"source": "doc['n'].value"}}}}))]
#[case::sort(json!({"sort": {"_script": {"type": "number", "script": "doc['n'].value"}}}))]
#[case::field(json!({"script_fields": {"a": {"script": "doc['n'].value"}}}))]
#[case::aggregation(json!({"size": 0, "aggs": {"a": {"filter": script("doc['n'].value > 0")}}}))]
fn a_failure_ends_the_search(items: Items, #[case] body: Value) {
    let error = root(&items.search(&body).unwrap_err());

    assert!(
        error.starts_with("A document doesn't have a value"),
        "{error}"
    );
}

#[rstest]
fn a_script_groups_documents(items: Items) {
    let body = json!({"size": 0, "aggs": {
        "many": {"filter": script("doc['n'].size() > 1")},
        "each": {"filters": {"filters": {"a": script("doc['k'].size() > 0"), "b": script("doc['k'].size() == 0")}}},
    }});

    let found = items.search(&body).unwrap().aggregations.unwrap();

    assert_eq!(found["many"]["doc_count"], 1);
    assert_eq!(found["each"]["buckets"]["a"]["doc_count"], 4);
    assert_eq!(found["each"]["buckets"]["b"]["doc_count"], 1);
}
