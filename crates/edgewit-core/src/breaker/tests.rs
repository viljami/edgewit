use serde_json::json;

use super::{Charge, bucket, grew, size_of, size_sent};

#[test]
fn a_search_inside_another_counts_on_its_own() {
    let outer = Charge::new();
    grew(100);
    {
        let inner = Charge::new();
        grew(10);
        assert_eq!(inner.check("inner"), Ok(()));
        assert_eq!(inner.held(), 110, "it holds the outer growth meanwhile");
    }
    assert_eq!(outer.check("outer"), Ok(()));
    assert_eq!(outer.held(), 100);
}

#[test]
fn what_a_search_keeps_leaves_the_one_around_it_counting() {
    let outer = Charge::new();
    grew(100);
    let inner = Charge::new();
    grew(10);
    assert_eq!(inner.check("inner"), Ok(()));
    let kept = inner.keep();
    grew(1000);
    drop(kept);
    assert_eq!(outer.check("outer"), Ok(()));
    assert_eq!(outer.held(), 1100);
}

#[test]
fn growth_outside_a_search_is_not_counted() {
    grew(100);
    let charge = Charge::new();
    assert_eq!(charge.check("a"), Ok(()));
    assert_eq!(charge.held(), 0);
}

#[test]
fn released_bytes_are_no_longer_held() {
    let charge = Charge::new();
    grew(100);
    assert_eq!(charge.check("a"), Ok(()));
    charge.release(60);
    assert_eq!(charge.held(), 40);
    charge.release(1000);
    assert_eq!(charge.held(), 0);
}

#[test]
fn a_values_size_counts_its_texts_names_and_maps() {
    let value = std::mem::size_of::<serde_json::Value>();
    assert_eq!(size_of(&json!(1)), value);
    assert_eq!(size_of(&json!(["abc"])), 2 * value + 16);
    assert_eq!(size_of(&json!({})), value);
    // A map keeps a part of 640 bytes for up to five names, and each name's text.
    assert_eq!(size_of(&json!({"name": "abc"})), value + 640 + 16 + 16);
    let six = json!({"a": 1, "b": 2, "c": 3, "d": 4, "e": 5, "f": 6});
    assert_eq!(size_of(&six), value + 2 * 640 + 6 * 16);
}

#[test]
fn a_bucket_counts_itself_but_not_the_buckets_inside_it() {
    let value = std::mem::size_of::<serde_json::Value>();
    let leaf = json!({"key": "abc", "doc_count": 2});
    let own = value + 640 + 2 * 16 + (value + 16) + value;
    assert_eq!(bucket(leaf.as_object().unwrap()), own);
    let outer = json!({"key": "abc", "doc_count": 2, "inner": {"buckets": [leaf.clone(), leaf]}});
    // The inner aggregation adds its name, and its own map with one name; its buckets were counted before.
    assert_eq!(
        bucket(outer.as_object().unwrap()),
        own + 16 + value + 640 + 16
    );
}

#[test]
fn an_answer_counts_itself_and_its_text_twice() {
    let value = json!({"name": ["abc", 1]});
    // `{"name":["abc",1]}` and a little more.
    assert_eq!(size_sent(&value), size_of(&value) + 2 * 25);
}
