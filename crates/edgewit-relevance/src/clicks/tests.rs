use serde_json::{Value, json};

use super::Clicks;

fn event(action: &str, query: &str, id: &str, place: i64) -> Value {
    json!({
        "action_name": action, "user_query": query,
        "event_attributes": {"object": {"object_id": id}, "position": {"ordinal": place}},
    })
}

fn count(clicks: &mut Clicks, times: usize, event: &Value) {
    (0..times).for_each(|_| clicks.count(event));
}

#[test]
fn clicks_over_expected_clicks() {
    let mut clicks = Clicks::new(3);
    // At place 1, 3 of 8 are clicked, and at place 2, 1 of 6.
    count(&mut clicks, 4, &event("impression", "hat", "a", 1));
    count(&mut clicks, 2, &event("CLICK", "hat", "a", 1));
    count(&mut clicks, 4, &event("impression", "shoe", "b", 1));
    count(&mut clicks, 1, &event("click", "shoe", "b", 1));
    count(&mut clicks, 6, &event("Impression", "hat", "c", 2));
    count(&mut clicks, 1, &event("click", "hat", "c", 2));
    // The best place counts for a document with two.
    count(&mut clicks, 4, &event("impression", "shoe", "b", 3));
    // Beyond the last place, and one that nobody saw.
    count(&mut clicks, 2, &event("impression", "shoe", "d", 3));
    count(&mut clicks, 2, &event("click", "shoe", "d", 3));
    count(&mut clicks, 2, &event("click", "shoe", "e", 0));
    count(&mut clicks, 9, &event("hover", "shoe", "f", 1));
    let ratings = json!([
        {"query": "hat", "ratings": [
            {"docId": "a", "rating": "1.333"}, {"docId": "c", "rating": "1.000"}
        ]},
        {"query": "shoe", "ratings": [
            {"docId": "b", "rating": "0.333"}, {"docId": "d", "rating": "0.000"},
            {"docId": "e", "rating": "0.000"}, {"docId": "f", "rating": "0.000"}
        ]},
    ]);
    assert_eq!(Value::Array(clicks.ratings()), ratings);
}

#[test]
fn events_that_lack_something_do_not_count() {
    let mut clicks = Clicks::new(3);
    clicks.count(&json!({"action_name": "click", "user_query": "hat"}));
    clicks.count(&json!({}));
    assert_eq!(clicks.ratings(), Vec::<Value>::new());
}
