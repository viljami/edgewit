use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::json_tree;

/// The values the `include` and `exclude` of `body` take.
fn read(body: &Value) -> Result<IncludeExclude, IndexError> {
    let node = json_tree::parse(&body.to_string()).unwrap();
    let mut given = None;
    for field in node.fields().unwrap() {
        given = parse("terms", given, field)?;
    }
    Ok(given.unwrap())
}

/// Those of `keys` that get a bucket in a field `typed`.
fn taken(body: &Value, typed: &Typed, keys: &[Key]) -> Vec<Key> {
    let accept = read(body).unwrap().on("a", typed).unwrap();
    let taken = keys.iter().filter(|key| accept.takes(key));
    taken.cloned().collect()
}

fn texts(texts: &[&str]) -> Vec<Key> {
    texts.iter().map(|text| Key::Text((*text).into())).collect()
}

#[rstest]
#[case::include(json!({"include": "a.*"}), &["apple", "avocado"])]
#[case::exclude(json!({"exclude": "a.*"}), &["banana"])]
#[case::both(json!({"include": ".*a.*", "exclude": "ap.*"}), &["avocado", "banana"])]
#[case::exclude_first(json!({"exclude": "ap.*", "include": "a.*"}), &["avocado"])]
#[case::listed(json!({"include": ["apple", "fig"]}), &["apple"])]
#[case::not_listed(json!({"exclude": ["apple"]}), &["avocado", "banana"])]
#[case::listed_but(json!({"include": ["apple", "banana"], "exclude": ["apple"]}), &["banana"])]
#[case::none_listed(json!({"include": []}), &[])]
fn texts_get_a_bucket(#[case] body: Value, #[case] expected: &[&str]) {
    let all = texts(&["apple", "avocado", "banana"]);
    assert_eq!(taken(&body, &Typed::Keyword, &all), texts(expected));
}

#[rstest]
#[case::listed(json!({"include": [2, "3"]}), &[2, 3])]
#[case::not_listed(json!({"exclude": [2]}), &[1, 3])]
#[case::fraction(json!({"include": [2.5]}), &[2])]
#[case::empty_list(json!({"include": []}), &[1, 2, 3])]
fn numbers_get_a_bucket(#[case] body: Value, #[case] expected: &[i64]) {
    let keys = |numbers: &[i64]| numbers.iter().copied().map(Key::Long).collect::<Vec<_>>();
    let got = taken(&body, &Typed::Integer, &keys(&[1, 2, 3]));
    assert_eq!(got, keys(expected));
}

/// Each value is in one partition, and the hashes are those OpenSearch computes: the compat tests compare them.
#[rstest]
#[case::texts(Typed::Keyword, texts(&["apple", "avocado", "banana", "cherry"]))]
#[case::numbers(Typed::Integer, (-5..5).map(Key::Long).collect())]
#[case::fractions(Typed::Float, vec![Key::Double(-1.5), Key::Double(0.0), Key::Double(2.5)])]
#[case::addresses(Typed::Ip, texts(&["10.0.0.1", "::1"]))]
fn partitions_split_the_values(#[case] typed: Typed, #[case] keys: Vec<Key>) {
    let part = |partition| {
        let body = json!({"include": {"partition": partition, "num_partitions": 3}});
        taken(&body, &typed, &keys)
    };
    let mut all: Vec<Key> = (0..3).flat_map(part).collect();
    all.sort();
    let mut keys = keys.clone();
    keys.sort();
    assert_eq!(all, keys);
}

#[rstest]
#[case::mixed(
    json!({"include": "a", "exclude": ["b"]}),
    "Cannot mix a regex-based include with a set-based method"
)]
#[case::mixed_other_way(
    json!({"include": ["a"], "exclude": "b"}),
    "Cannot mix a set-based include with a regex-based method"
)]
#[case::partition_and_exclude(
    json!({"include": {"partition": 0, "num_partitions": 2}, "exclude": "b"}),
    "Cannot specify any excludes when using a partition-based include"
)]
#[case::partition_too_high(
    json!({"include": {"partition": 2, "num_partitions": 2}}),
    "Partition must be >=0 and < numPartition which is 2"
)]
#[case::partition_below_zero(
    json!({"include": {"partition": -1, "num_partitions": 2}}),
    "Partition must be >=0 and < numPartition which is 2"
)]
#[case::no_partition(
    json!({"include": {"num_partitions": 2}}),
    "Missing [partition] parameter for partition-based include"
)]
#[case::no_count(
    json!({"include": {"partition": 2}}),
    "Missing [num_partitions] parameter for partition-based include"
)]
#[case::unknown_parameter(
    json!({"include": {"partitions": 2}}),
    "Unknown parameter in Include/Exclude clause: partitions"
)]
#[case::list_in_a_list(
    json!({"exclude": [[]]}),
    "Array elements in include/exclude clauses should be string values"
)]
fn settings_that_do_not_fit_are_refused(#[case] body: Value, #[case] why: &str) {
    let error = read(&body).unwrap_err();
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!(cause.reason, why);
}

#[rstest]
#[case::number(json!({"include": 1}), "[1:12] [terms] include doesn't support values of type: VALUE_NUMBER")]
#[case::excluded_partition(
    json!({"exclude": {"partition": 0}}),
    "[1:12] [terms] exclude doesn't support values of type: START_OBJECT"
)]
fn other_types_are_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(read(&body).unwrap_err().reason, reason);
}

#[rstest]
#[case::numbers(json!({"include": "1"}), Typed::Integer, "an array of numeric values")]
#[case::addresses(json!({"exclude": "1.*"}), Typed::Ip, "an array of values")]
#[case::malformed(json!({"include": "a("}), Typed::Keyword, "unexpected end-of-string")]
#[case::not_a_number(json!({"include": ["x"]}), Typed::Integer, "For input string: \"x\"")]
#[case::not_an_address(json!({"include": ["x"]}), Typed::Ip, "'x' is not an IP string literal.")]
fn a_field_refuses_what_it_cannot_hold(
    #[case] body: Value,
    #[case] typed: Typed,
    #[case] why: &str,
) {
    let error = read(&body).unwrap().on("a", &typed).unwrap_err();
    assert!(error.reason.contains(why), "{}", error.reason);
}

#[test]
fn a_regular_expression_past_the_limit_is_refused() {
    let limits = Limits::default();
    let of = |length: usize| read(&json!({"exclude": "a".repeat(length)})).unwrap();
    assert!(of(1000).check_length(&limits).is_ok());
    let error = of(1001).check_length(&limits).unwrap_err();
    assert!(error.reason.contains("[1001]"), "{}", error.reason);
}

/// The buckets that OpenSearch 3.10.1 gives for each of 7 partitions.
#[rstest]
#[case::texts(
    Typed::Keyword,
    texts(&["red", "a longer word", "green", "blue", "", "é"]),
    &[1, 2, 2, 3, 4, 5]
)]
#[case::numbers(
    Typed::Integer,
    [0, 1, 7, 1 << 40, -(1 << 40), -1, 42].map(Key::Long).to_vec(),
    &[0, 1, 2, 4, 5, 5, 5]
)]
#[case::large_numbers(Typed::Integer, vec![Key::Big(1 << 63), Key::Big(u64::MAX)], &[5, 5])]
#[case::fractions(
    Typed::Double,
    [0.0, 1.5, -1.5, -1e-300, 3.0, 4.0, 5.0, 1e300].map(Key::Double).to_vec(),
    &[0, 0, 0, 1, 2, 6, 5, 5]
)]
#[case::addresses(
    Typed::Ip,
    ["10.0.0.4", "10.0.0.3", "0.0.0.0", "10.0.0.5", "2001:db8::1", "::1"]
        .map(|address| Key::Text(ip::encode(address).unwrap().into()))
        .to_vec(),
    &[1, 2, 3, 4, 5, 6]
)]
fn a_value_is_in_the_partition_of_opensearch(
    #[case] typed: Typed,
    #[case] keys: Vec<Key>,
    #[case] expected: &[usize],
) {
    let partitions: Vec<Vec<Key>> = (0..7)
        .map(|n| {
            let body = json!({"include": {"partition": n, "num_partitions": 7}});
            taken(&body, &typed, &keys)
        })
        .collect();
    let of = |key: &Key| partitions.iter().position(|keys| keys.contains(key));
    let got: Vec<usize> = keys.iter().filter_map(of).collect();
    assert_eq!(got, expected);
    assert_eq!(partitions.concat().len(), keys.len());
}
