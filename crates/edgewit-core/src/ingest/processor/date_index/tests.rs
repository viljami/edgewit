//! `date_index_name`, against what OpenSearch 3.10.1 answers.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run_with};

#[rstest]
#[case(json!({"index_name_prefix": "logs-", "date_rounding": "M"}), json!({"d": "2026-12-19T10:00:00.000Z"}),
    Ok("<logs-{2026-12-19||/M{yyyy-MM-dd|UTC}}>"))]
#[case(json!({"date_rounding": "d", "index_name_format": "yyyy.MM.dd", "date_formats": ["dd/MM/yyyy"]}), json!({"d": "19/12/2026"}),
    Ok("<{2026.12.19||/d{yyyy.MM.dd|UTC}}>"))]
#[case(json!({"date_rounding": "w", "timezone": "Europe/Helsinki", "date_formats": ["ISO8601"]}), json!({"d": "2026-12-19T10:00:00Z"}),
    Ok("<{2026-12-19||/w{yyyy-MM-dd|Europe/Helsinki}}>"))]
#[case(json!({"date_rounding": "d", "timezone": "+02:00"}), json!({"d": "2026-12-19T23:00:00.000Z"}),
    Ok("<{2026-12-19||/d{yyyy-MM-dd|+02:00}}>"))]
#[case(json!({"date_rounding": "{{r}}", "index_name_format": "{{f}}"}), json!({"d": "2026-12-19T10:00:00.000Z", "r": "M", "f": "yyyy.MM"}),
    Ok("<{2026.12||/M{yyyy.MM|UTC}}>"))]
#[case(json!({"date_rounding": "d", "date_formats": ["UNIX_MS"]}), json!({"d": 1_766_140_200_000_i64}),
    Ok("<{2025-12-19||/d{yyyy-MM-dd|UTC}}>"))]
#[case::locale(json!({"date_rounding": "d", "locale": "fr-FR", "date_formats": ["d MMMM yyyy"], "index_name_format": "MMMM"}), json!({"d": "2 février 2024"}),
    Ok("<{Feb||/d{MMMM|UTC}}>"))]
#[case::no_locale_is_english(json!({"date_rounding": "d", "date_formats": ["d MMMM yyyy"]}), json!({"d": "2 February 2024"}),
    Ok("<{2024-02-02||/d{yyyy-MM-dd|UTC}}>"))]
#[case::offset_without_a_zone(json!({"date_rounding": "d", "date_formats": ["strict_date_time"]}), json!({"d": "2024-02-02T00:00:00.000+02:00"}),
    Ok("<{2024-02-01||/d{yyyy-MM-dd|UTC}}>"))]
#[case::offset_in_a_zone(json!({"date_rounding": "d", "date_formats": ["strict_date_time"], "timezone": "UTC"}), json!({"d": "2024-02-02T00:00:00.000+02:00"}),
    Ok("<{2024-02-02||/d{yyyy-MM-dd|UTC}}>"))]
#[case(json!({"date_rounding": "d"}), json!({"d": "2026-12-19"}), Err("unable to parse date [2026-12-19]"))]
#[case(json!({"date_rounding": "d"}), json!({"d": null}), Err("unable to parse date [null]"))]
#[case(json!({"date_rounding": "d"}), json!({}), Err("field [d] not present as part of path [d]"))]
fn date_index_name_writes_a_date_math_name(
    #[case] options: Value,
    #[case] source: Value,
    #[case] expected: Result<&str, &str>,
) {
    let mut options = options;
    options["field"] = json!("d");
    let out = run_with(&json!([{"date_index_name": options}]), &source, &[]).map(|out| {
        out.unwrap()["_index"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    });
    assert_eq!(out, expected.map(str::to_owned).map_err(str::to_owned));
}

#[rstest]
#[case(json!({"field": "d"}), "[date_rounding] required property is missing")]
#[case(json!({"field": "d", "date_rounding": "d", "timezone": "Nope/X"}), "java.time.zone.ZoneRulesException: Unknown time-zone ID: Nope/X")]
#[case(json!({"field": "d", "date_rounding": "d", "locale": "fr_FR"}), "java.lang.IllegalArgumentException: Invalid language tag specified: fr_FR")]
#[case(json!({"field": "d", "date_rounding": "d", "date_formats": "ISO8601"}), "[date_formats] property isn't a list, but of type [java.lang.String]")]
fn date_index_name_refuses_bad_options(#[case] options: Value, #[case] reason: &str) {
    assert_eq!(refusal(&json!({"date_index_name": options})), reason);
}
