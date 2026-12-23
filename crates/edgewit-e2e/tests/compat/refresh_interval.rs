//! `index.refresh_interval` takes the time values of OpenSearch 3.10.1 and refuses the others, on creation and later.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const NO_UNIT: &str = "failed to parse setting [index.refresh_interval] with value [V] as a time value: unit is \
                       missing or unrecognized";

#[rstest]
#[case::no_number(json!("bogus"), "failed to parse [V]", Some("bogu"))]
#[case::a_fraction(json!("1.5s"), "failed to parse [V], fractional time values are not supported", Some("1.5"))]
#[case::no_unit(json!("5"), NO_UNIT, None)]
#[case::a_number(json!(5), NO_UNIT, None)]
#[case::empty(json!(""), NO_UNIT, None)]
#[case::negative(
    json!("-5s"),
    "failed to parse setting [index.refresh_interval] with value [V] as a time value: negative durations are not \
     supported",
    None
)]
#[case::one_second_below(
    json!("-1s"),
    "failed to parse value [V] for setting [index.refresh_interval], must be >= [-1]",
    None
)]
#[tokio::test]
async fn a_value_that_is_no_time_is_refused(
    #[case] value: Value,
    #[case] reason: &str,
    #[case] number: Option<&str>,
) {
    let name = unique_name("refresh-interval");
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    let reason = reason.replace("[V]", &format!("[{text}]"));
    let mut expected = json!({"type": "illegal_argument_exception", "reason": reason});
    expected["root_cause"] = json!([expected.clone()]);
    if let Some(number) = number {
        let cause = format!("For input string: \"{number}\"");
        expected["caused_by"] = json!({"type": "number_format_exception", "reason": cause});
    }
    let settings = json!({"index.refresh_interval": value});

    let body = json!({"settings": settings}).to_string();
    let (status, answer) = call("PUT", &format!("/{name}"), Some(&body)).await;
    assert_eq!((status.as_u16(), &answer["error"]), (400, &expected));

    put_index(&name, None).await;
    let path = format!("/{name}/_settings");
    let (status, answer) = call("PUT", &path, Some(&settings.to_string())).await;
    assert_eq!((status.as_u16(), &answer["error"]), (400, &expected));
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::never("-1")]
#[case::zero("0")]
#[case::spaces("5 s")]
#[case::upper_case("1S")]
#[case::days("1d")]
#[case::micros("100micros")]
#[tokio::test]
async fn a_time_value_is_kept_as_given(#[case] value: &str) {
    let name = unique_name("refresh-interval");
    let body = json!({"settings": {"index.refresh_interval": value}});
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    let path = format!("/{name}/_settings/index.refresh_interval?flat_settings=true");
    let shown = ok("GET", &path, None).await;
    assert_eq!(shown[&name]["settings"]["index.refresh_interval"], value);
    delete_index_quietly(&name).await;
}
