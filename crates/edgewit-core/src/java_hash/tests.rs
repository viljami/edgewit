use rstest::rstest;
use serde_json::Value;

use super::{copied, hash, in_map_order};

/// Hashes from Java.
#[rstest]
#[case::empty("", 0)]
#[case::word("hello", 99_162_322)]
#[case::negative("polygenelubricants", i32::MIN)]
#[case::surrogates("😀", 1_772_899)]
fn a_text_has_its_java_hash(#[case] text: &str, #[case] expected: i32) {
    assert_eq!(hash(text), expected);
}

#[rstest]
#[case::small(&["b", "d", "f", "i", "k", "n", "o", "t", "ts"], &["b", "d", "t", "f", "i", "k", "n", "o", "ts"])]
#[case::same_bucket(&["t", "d"], &["t", "d"])]
#[case::full(
    &["alpha", "beta", "delta", "epsilon", "eta", "g", "gamma", "iota", "ip", "kappa", "lambda", "mu"],
    &["epsilon", "iota", "lambda", "eta", "alpha", "g", "ip", "delta", "mu", "kappa", "beta", "gamma"],
)]
#[case::grown(
    &["alpha", "beta", "delta", "epsilon", "eta", "g", "gamma", "iota", "ip", "kappa", "lambda", "mu", "nu", "t", "theta", "xi", "zeta"],
    &["zeta", "iota", "g", "ip", "nu", "delta", "mu", "theta", "epsilon", "xi", "lambda", "eta", "t", "alpha", "kappa", "beta", "gamma"],
)]
fn keys_come_in_the_order_of_a_java_map(#[case] keys: &[&str], #[case] expected: &[&str]) {
    let mut keys = keys.to_vec();

    in_map_order(&mut keys, |key| key);

    assert_eq!(keys, expected);
}

/// The orders are those of Java 25 for the first words of the list.
#[rstest]
#[case::two(&["beta", "alpha"])]
#[case::three(&["delta", "beta", "alpha"])]
#[case::six(&["epsilon", "delta", "eta", "beta", "alpha", "g"])]
#[case::twelve(&["epsilon", "iota", "lambda", "eta", "alpha", "g", "ip", "delta", "mu", "kappa", "beta", "gamma"])]
fn a_copy_is_no_larger_than_its_entries_need(#[case] expected: &[&str]) {
    let map = expected
        .iter()
        .map(|key| ((*key).to_owned(), Value::Null))
        .collect();

    let keys: Vec<&str> = copied(&map).into_iter().map(|(key, _)| key).collect();

    assert_eq!(keys, expected);
}
