//! Scripts that give the values of an aggregation, where the compatibility tests cannot look.

use rstest::rstest;

use super::{buckets::index_of, json, root};

/// A script sees the object that it runs for, not the document around it.
#[rstest]
#[case::whole(json!({"sum": {"script": "doc['hops.n'].size() + doc['n'].size()"}}), 3.0)]
#[case::each(json!({"sum": {"field": "hops.n", "script": "_value * 10"}}), 60.0)]
#[case::counted(json!({"scripted_metric": {
    "init_script": "state.n = 0",
    "map_script": "state.n += doc['hops.n'].value",
    "combine_script": "state.n",
    "reduce_script": "double all = 0; for (n in states) { all += n } all",
}}), 6.0)]
fn a_script_runs_on_objects(#[case] agg: serde_json::Value, #[case] expected: f64) {
    let index = index_of([
        json!({"n": 7, "hops": [{"n": 1}, {"n": 2}]}),
        json!({"n": 7, "hops": {"n": 3}}),
        json!({"n": 7}),
    ]);
    let aggs = json!({"in": {"nested": {"path": "hops"}, "aggs": {"x": agg}}});
    let found = index.aggregate("visits", &aggs).unwrap();
    assert_eq!(found["in"]["x"]["value"], json!(expected), "{found}");
}

/// The first error of a script is that of the search, also when others follow.
#[test]
fn an_error_of_a_script_ends_the_search() {
    let index = index_of((0..500).map(|n| json!({"n": n})));
    let aggs = json!({"x": {"sum": {"script": "[1, 2].get((int) doc['n'].value)"}}});
    let error = index.aggregate("visits", &aggs).unwrap_err();
    assert_eq!(root(&error).reason, "Index 2 out of bounds for length 2");
}
