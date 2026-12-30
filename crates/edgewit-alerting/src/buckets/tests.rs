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
        "lists": {"buckets": [{"key": ["a", "b"], "key_as_string": "a|b", "doc_count": 1}]},
        "unnamed": {"buckets": [{"key": ["a", "b"], "doc_count": 1}]},
        "single": {"value": 1.0},
    }})
}

fn picked(parent: &str, source: &str, path: &str, policy: &str) -> Result<Vec<String>, String> {
    let mut condition = condition(source, path);
    condition["parent_bucket_path"] = json!(parent);
    condition["gap_policy"] = json!(policy);
    let buckets = selector(&condition)
        .unwrap()
        .pick(&answer(), &Scripts::default())?;
    Ok(buckets
        .iter()
        .map(|bucket| format!("{}@{}", bucket.id(), bucket.index))
        .collect())
}

#[rstest]
#[case::count("hosts", "params.v < 3", "_count", "skip", &["7@1"])]
#[case::metric("hosts", "params.v > 4", "cpu", "skip", &["a@0"])]
#[case::a_gap_is_no_number("hosts", "Double.isNaN(params.v)", "cpu", "skip", &["7@1"])]
#[case::a_gap_as_zero("hosts", "params.v >= 0", "cpu", "insert_zeros", &["a@0", "7@1"])]
#[case::statistic("hosts", "params.v > 4", "s.max", "skip", &["a@0"])]
#[case::inside("hosts", "params.v > 1", "in>cpu", "skip", &["7@1"])]
#[case::percentile("pairs", "params.v == 4", "p[50.0]", "skip", &["a#1@0"])]
#[case::named_buckets("names", "params.v > 2", "_count", "skip", &["ok@1"])]
#[case::parent_inside("outer>hosts", "params.v == 1", "_count", "skip", &["z@0"])]
#[case::key("numbers", "params.v > 400", "_key", "skip", &["500@1"])]
#[case::none("hosts", "false", "_count", "skip", &[])]
#[case::no_such_aggregation("hosts", "params.v == null", "zz", "skip", &["a@0", "7@1"])]
#[case::a_list_as_key("lists", "true", "_count", "skip", &["a|b@0"])]
#[case::a_list_without_a_text("unnamed", "true", "_count", "skip", &["[\"a\",\"b\"]@0"])]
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
#[case::text("hosts", "true", "_key", "[_key] leads to no number in a bucket")]
#[case::number("hosts", "params.v + 1", "_count", "runtime error")]
#[case::unreadable("hosts", "foo bar(", "_count", "compile error")]
#[case::thrown("hosts", "throw new Exception('no')", "_count", "runtime error")]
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
#[case::paths("buckets_path", json!(null), "Unexpected token VALUE_NULL in [high].")]
#[case::path("buckets_path", json!({"v": null}), "A path of [buckets_path] must not be null")]
#[case::policy(
    "gap_policy",
    json!("x"),
    "Invalid gap policy: [x], accepted values: [insert_zeros, skip]"
)]
#[case::number("foo", json!(1), "Unexpected token VALUE_NUMBER in [high].")]
#[case::flag("foo", json!(true), "Unexpected token VALUE_BOOLEAN in [high].")]
#[case::word("foo", json!("a"), "Unknown key for a VALUE_STRING in [high]: [foo].")]
#[case::list("foo", json!([]), "Unknown key for a START_ARRAY in [high]: [foo].")]
#[case::object("foo", json!({}), "Unknown key for a START_OBJECT in [high]: [foo].")]
#[case::empty_filter("filter", json!({}), "A filter needs [include] or [exclude]")]
#[case::filter_of_a_source(
    "composite_agg_filter",
    json!({"a": 5}),
    "A filter needs [include] or [exclude]"
)]
#[case::lang(
    "script",
    json!({"source": "true", "options": {"a": "b"}}),
    "illegal compiler options [{a=b}] specified"
)]
fn a_condition_that_cannot_be_used_is_refused(
    #[case] field: &str,
    #[case] value: Value,
    #[case] reason: &str,
) {
    let mut condition = condition("true", "_count");
    condition[field] = value;
    let refusal = selector(&condition).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, reason));
}

#[rstest]
#[case::paths("buckets_path")]
#[case::script("script")]
#[case::parent("parent_bucket_path")]
fn a_condition_needs_its_fields(#[case] field: &str) {
    let mut condition = condition("true", "_count");
    condition.as_object_mut().unwrap().remove(field);
    let reason = format!("Missing required field [{field}] for bucket_selector aggregation [high]");
    assert_eq!(selector(&condition), Err(Refusal::parsing(reason)));
}

#[rstest]
#[case::text(json!("_count"), json!({"_value": "_count"}))]
#[case::list(json!(["_count", "cpu"]), json!({"_value0": "_count", "_value1": "cpu"}))]
#[case::number(json!({"v": 5}), json!({"v": "5"}))]
fn paths_have_names(#[case] paths: Value, #[case] named: Value) {
    let mut condition = condition("true", "_count");
    condition["buckets_path"] = paths;
    assert_eq!(
        selector(&condition).unwrap().render()["buckets_path"],
        named
    );
}

#[rstest]
#[case::text(json!("params.v > 1"), json!({"source": "params.v > 1", "lang": "painless"}))]
#[case::stored(json!({"id": "x", "params": {"a": 1}}), json!({"id": "x", "params": {"a": 1}}))]
#[case::expression(
    json!({"source": "a", "lang": "expression"}),
    json!({"source": "a", "lang": "expression"})
)]
fn a_script_is_shown_in_full(#[case] script: Value, #[case] shown: Value) {
    let mut condition = condition("true", "_count");
    condition["script"] = script;
    assert_eq!(selector(&condition).unwrap().render()["script"], shown);
}

#[test]
fn a_script_has_params_of_its_own_under_those_of_the_bucket() {
    let mut condition = condition("true", "_count");
    condition["script"] = json!({
        "source": "params.v > params.most",
        "params": {"most": 1, "v": 0},
    });
    let picked = selector(&condition)
        .unwrap()
        .pick(&answer(), &Scripts::default())
        .unwrap();
    assert_eq!(picked.len(), 1);
    assert_eq!(picked[0].keys, ["a"]);
}

#[test]
fn only_the_buckets_of_the_filter_are_looked_at() {
    let mut condition = condition("true", "_count");
    condition["filter"] = json!({"exclude": ["a"]});
    condition["parent_bucket_path"] = json!("outer>hosts");
    let selector = selector(&condition).unwrap();
    assert_eq!(selector.render(), condition);
    assert_eq!(
        selector.pick(&answer(), &Scripts::default()).unwrap().len(),
        1
    );
    condition["filter"] = json!({"exclude": ["z"]});
    let selector = self::selector(&condition).unwrap();
    assert_eq!(
        selector.pick(&answer(), &Scripts::default()),
        Ok(Vec::new())
    );
}
