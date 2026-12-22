//! The settings that limit mappings: their defaults, their ranges and how `GET` shows them.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use rstest::rstest;
use serde_json::json;

use crate::{
    call::{ok, refused},
    index::delete_index_quietly,
    limits_mapping::{Refusal, created, illegal},
};

/// The mapping limits' settings, their defaults and lowest values.
const SETTINGS: [(&str, &str, i64); 5] = [
    ("index.mapping.total_fields.limit", "1000", 0),
    ("index.mapping.depth.limit", "20", 1),
    ("index.mapping.nested_fields.limit", "50", 0),
    ("index.mapping.nested_objects.limit", "10000", 0),
    ("index.mapping.field_name_length.limit", "50000", 1),
];

#[tokio::test]
async fn every_limit_is_a_setting_with_a_default() {
    let index = created(&json!({}), json!({})).await;
    let path = format!("/{index}/_settings");
    let with_defaults = format!("{path}?include_defaults=true&flat_settings=true");

    let before = ok("GET", &with_defaults, None).await;
    let mut wrong = Vec::new();
    for (name, _, _) in SETTINGS {
        for value in ["-1", "\"x\"", "1.5"] {
            let body = format!(r#"{{"{name}": {value}}}"#);
            wrong.push(refused("PUT", &path, Some(&body)).await);
        }
        ok("PUT", &path, Some(&format!(r#"{{"{name}": 7}}"#))).await;
    }
    let after = ok("GET", &with_defaults, None).await;
    let nested = ok("GET", &path, None).await;

    delete_index_quietly(&index).await;
    let expected: Vec<Refusal> = SETTINGS
        .iter()
        .flat_map(|(name, _, least)| {
            [
                format!("Failed to parse value [-1] for setting [{name}] must be >= {least}"),
                format!("Failed to parse value [x] for setting [{name}]"),
                format!("Failed to parse value [1.5] for setting [{name}]"),
            ]
        })
        .map(|reason| illegal(&reason))
        .collect();
    assert_eq!(wrong, expected);
    for (name, default, _) in SETTINGS {
        assert_eq!(before[&index]["defaults"][name], default, "{name}");
        assert_eq!(before[&index]["settings"].get(name), None, "{name}");
        assert_eq!(after[&index]["settings"][name], "7", "{name}");
        assert_eq!(after[&index]["defaults"].get(name), None, "{name}");
    }
    assert_eq!(
        nested[&index]["settings"]["index"]["mapping"],
        json!({
            "total_fields": {"limit": "7"}, "depth": {"limit": "7"}, "nested_fields": {"limit": "7"},
            "nested_objects": {"limit": "7"}, "field_name_length": {"limit": "7"},
        })
    );
}

#[rstest]
#[case::depth("index.mapping.depth.limit", 1000, "opensearch.xcontent.depth.max")]
#[case::name(
    "index.mapping.field_name_length.limit",
    50_000,
    "opensearch.xcontent.name.length.max"
)]
#[tokio::test]
async fn two_limits_have_a_ceiling(
    #[case] name: &str,
    #[case] ceiling: u64,
    #[case] property: &str,
) {
    let index = created(&json!({}), json!({})).await;
    let path = format!("/{index}/_settings");

    ok("PUT", &path, Some(&json!({name: ceiling}).to_string())).await;
    let above = json!({name: ceiling + 1}).to_string();
    let above = refused("PUT", &path, Some(&above)).await;

    delete_index_quietly(&index).await;
    assert_eq!(
        above,
        illegal(&format!(
            "The provided value {} of the index setting '{name}' exceeds per-JVM configured limit of {ceiling}. Please \
             change the setting value or increase per-JVM limit using '{property}' system property.",
            ceiling + 1
        ))
    );
}
