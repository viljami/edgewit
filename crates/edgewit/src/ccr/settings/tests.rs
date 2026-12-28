use edgewit_core::{error::ErrorKind, settings::Update};
use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{Own, difference, of_body, taken};
use crate::error::OpenSearchError;

fn own(entries: &[(&str, Option<&str>)]) -> Own {
    let entries = entries.iter();
    entries
        .map(|(key, value)| ((*key).to_owned(), value.map(str::to_owned)))
        .collect()
}

#[rstest]
#[case::none(json!({}), own(&[]))]
#[case::empty(json!({"settings": {}}), own(&[]))]
#[case::nested(
    json!({"settings": {"index": {"number_of_replicas": 0}}}),
    own(&[("index.number_of_replicas", Some("0"))])
)]
#[case::default(
    json!({"settings": {"index.refresh_interval": null}}),
    own(&[("index.refresh_interval", None)])
)]
#[case::a_block_is_passed_over(
    json!({"settings": {"index.blocks.write": true, "index.number_of_replicas": 2}}),
    own(&[("index.number_of_replicas", Some("2"))])
)]
fn a_body_gives_settings(#[case] body: Value, #[case] expected: Own) {
    let read = of_body(&body).map_err(|refused| OpenSearchError::from(refused).reason().to_owned());
    assert_eq!(read, Ok(expected));
}

#[rstest]
#[case::shards(
    json!({"number_of_shards": 2}),
    ErrorKind::IllegalArgumentException,
    "[index.number_of_shards] of a follower index is that of its leader"
)]
#[case::value(
    json!({"number_of_replicas": -1}),
    ErrorKind::IllegalArgumentException,
    "Failed to parse value [-1] for setting [index.number_of_replicas] must be >= 0"
)]
fn a_body_with_a_bad_setting_is_refused(
    #[case] settings: Value,
    #[case] kind: ErrorKind,
    #[case] reason: &str,
) {
    let refused = of_body(&json!({"settings": settings})).expect_err("a refusal");
    let refused = OpenSearchError::from(refused);
    assert_eq!(refused.said(), (kind.as_str(), reason));
}

#[test]
fn an_update_keeps_every_setting_a_follower_takes() {
    let body = json!({"index.routing.rebalance.enable": "none", "max_result_window": 5});
    let update = Update::from_body(body.to_string().as_bytes()).expect("an update");
    assert_eq!(
        taken(&update),
        own(&[("index.max_result_window", Some("5"))])
    );
}

#[test]
fn a_setting_left_out_goes_back_to_the_leaders() {
    let before = own(&[
        ("index.number_of_replicas", Some("0")),
        ("index.max_result_window", Some("5")),
        ("index.refresh_interval", Some("9s")),
    ]);
    let after = own(&[
        ("index.refresh_interval", None),
        ("index.priority", Some("3")),
    ]);
    let leaders = Map::from_iter([
        ("index.number_of_replicas".to_owned(), json!(1)),
        ("index.refresh_interval".to_owned(), json!("30s")),
    ]);
    assert_eq!(
        Value::from(difference(&before, &after, &leaders)),
        json!({
            "index.number_of_replicas": 1,
            "index.max_result_window": null,
            "index.refresh_interval": null,
            "index.priority": "3",
        })
    );
}
