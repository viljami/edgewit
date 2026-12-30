//! `scripted_metric` over several segments and buckets.

use super::{buckets::index_of, json};

/// Each bucket has a state of its own, whichever segment its documents are in.
#[test]
fn each_bucket_has_its_state() {
    let index = index_of((0..1_000).map(|n| json!({"n": n, "ok": n % 4 == 0})));
    let metric = json!({"scripted_metric": {
        "init_script": "state.seen = []",
        "map_script": "state.seen.add(doc['n'].value)",
        "combine_script": "state.seen",
        "reduce_script": "
            int count = 0; long sum = 0;
            for (seen in states) { count += seen.size(); for (n in seen) { sum += n } }
            [count, sum]",
    }});
    let aggs = json!({"ok": {"terms": {"field": "ok"}, "aggs": {"x": metric}}});
    let found = index.aggregate("visits", &aggs).unwrap();
    let shown = |at: usize| &found["ok"]["buckets"][at]["x"]["value"];
    assert_eq!(shown(0), &json!([750, 375_000]));
    assert_eq!(shown(1), &json!([250, 124_500]));
}

/// The params are those of one shard, so a script can keep something there.
#[test]
fn a_script_can_change_its_params() {
    let index = index_of((0..10).map(|n| json!({"n": n})));
    let aggs = json!({"x": {"scripted_metric": {
        "params": {"kept": []},
        "map_script": "params.kept.add(1); state.n = params.kept.size()",
        "combine_script": "state.n",
        "reduce_script": "states",
    }}});
    let found = index.aggregate("visits", &aggs).unwrap();
    assert_eq!(found["x"]["value"], json!([10]));
}
