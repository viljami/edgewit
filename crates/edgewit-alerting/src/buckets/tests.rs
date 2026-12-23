use rstest::rstest;

use super::*;

fn condition(source: &str, path: &str) -> Value {
    json!({
        "buckets_path": {"v": path},
        "parent_bucket_path": "hosts",
        "script": {"source": source, "lang": "painless"},
        "gap_policy": "skip",
    })
}

fn selector(condition: &Value) -> Result<Selector, Refusal> {
    Selector::parse(condition.as_object().unwrap(), "high")
}

fn answer() -> Value {
    json!({"aggregations": {
        "hosts": {"buckets": [
            {"key": "a", "doc_count": 3, "cpu": {"value": 5.0}, "s": {"max": 9.0}, "in": {"cpu": {"value": 1.0}}},
            {"key": 7, "doc_count": 1, "cpu": {"value": null}, "s": {"max": 1.0}, "in": {"cpu": {"value": 2.0}}},
        ]},
        "pairs": {"buckets": [{"key": {"h": "a", "n": 1}, "doc_count": 1, "p": {"values": {"50.0": 4.0}}}]},
        "names": {"buckets": {"err": {"doc_count": 2}, "ok": {"doc_count": 5}}},
        "outer": {"hosts": {"buckets": [{"key": "z", "doc_count": 1}]}},
        "numbers": {"buckets": [{"key": 200, "doc_count": 1}, {"key": 500, "doc_count": 1}]},
        "single": {"value": 1.0},
    }})
}

fn picked(parent: &str, source: &str, path: &str, policy: &str) -> Result<Vec<String>, String> {
    let mut condition = condition(source, path);
    condition["parent_bucket_path"] = json!(parent);
    condition["gap_policy"] = json!(policy);
    let buckets = selector(&condition).unwrap().pick(&answer())?;
    Ok(buckets
        .iter()
        .map(|bucket| format!("{}@{}", bucket.id(), bucket.index))
        .collect())
}

#[rstest]
#[case::count("hosts", "params.v < 3", "_count", "skip", &["7@1"])]
#[case::metric("hosts", "params.v > 4", "cpu", "skip", &["a@0"])]
#[case::a_gap_is_left_out("hosts", "params.v >= 0", "cpu", "skip", &["a@0"])]
#[case::a_gap_as_zero("hosts", "params.v >= 0", "cpu", "insert_zeros", &["a@0", "7@1"])]
#[case::statistic("hosts", "params.v > 4", "s.max", "skip", &["a@0"])]
#[case::inside("hosts", "params.v > 1", "in>cpu", "skip", &["7@1"])]
#[case::percentile("pairs", "params.v == 4", "p[50.0]", "skip", &["a#1@0"])]
#[case::named_buckets("names", "params.v > 2", "_count", "skip", &["ok@1"])]
#[case::parent_inside("outer>hosts", "params.v == 1", "_count", "skip", &["z@0"])]
#[case::key("numbers", "params.v > 400", "_key", "skip", &["500@1"])]
#[case::none("hosts", "false", "_count", "skip", &[])]
fn the_condition_picks_buckets(
    #[case] parent: &str,
    #[case] source: &str,
    #[case] path: &str,
    #[case] policy: &str,
    #[case] expected: &[&str],
) {
    let expected: Vec<String> = expected.iter().map(|id| (*id).to_owned()).collect();
    assert_eq!(picked(parent, source, path, policy), Ok(expected));
}

#[rstest]
#[case::no_aggregation("zz", "true", "_count", "[zz] has no buckets")]
#[case::no_buckets("single", "true", "_count", "[single] has no buckets")]
#[case::no_metric("hosts", "true", "zz", "[zz] leads to no number in a bucket")]
#[case::no_inner("hosts", "true", "zz>a", "[zz>a] leads to nothing in a bucket")]
#[case::text("hosts", "true", "_key", "[_key] leads to no number in a bucket")]
#[case::number(
    "hosts",
    "params.v + 1",
    "_count",
    "the script [params.v + 1] is no yes or no"
)]
#[case::unknown_param(
    "hosts",
    "params.zz > 1",
    "_count",
    "the script [params.zz > 1] failed: a value in the script is null"
)]
fn a_condition_that_cannot_tell_says_why(
    #[case] parent: &str,
    #[case] source: &str,
    #[case] path: &str,
    #[case] reason: &str,
) {
    assert_eq!(picked(parent, source, path, "skip"), Err(reason.to_owned()));
}

#[test]
fn a_condition_is_shown_as_it_was_given() {
    let mut value = condition("params.v > 1", "cpu");
    assert_eq!(selector(&value).unwrap().render(), value);
    value["gap_policy"] = json!("insert_zeros");
    assert_eq!(selector(&value).unwrap().render(), value);
}

#[rstest]
#[case::paths("buckets_path", json!(null), "[buckets_path] must be an object")]
#[case::path("buckets_path", json!({"v": 1}), "[v] of [buckets_path] must be a text")]
#[case::parent(
    "parent_bucket_path",
    json!(null),
    "Missing required field [parent_bucket_path] for bucket_selector aggregation [high]"
)]
#[case::script(
    "script",
    json!(null),
    "Missing required field [script] for bucket_selector aggregation [high]"
)]
#[case::policy("gap_policy", json!("x"), "Invalid gap policy: [x]")]
#[case::filter(
    "composite_agg_filter",
    json!({}),
    "[composite_agg_filter] is not supported by Edgewit: filter in the monitor's query"
)]
#[case::script_beyond_the_subset(
    "script",
    json!({"source": "new X()"}),
    "The script [new X()] of the trigger [high] is not supported by Edgewit: it may use params, numbers, arithmetic, \
     comparisons, && || ! ?:, if, return and Math functions"
)]
fn a_condition_that_cannot_be_used_is_refused(
    #[case] field: &str,
    #[case] value: Value,
    #[case] reason: &str,
) {
    let mut condition = condition("true", "_count");
    condition[field] = value;
    assert_eq!(selector(&condition), Err(Refusal::bad(reason)));
}
