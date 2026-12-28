use rstest::rstest;
use serde_json::{Value, json};
use tracing::level_filters::LevelFilter as At;

use super::{check, read};

#[rstest]
#[case::all("logger._root", "warn", Some(("", At::WARN)))]
#[case::server("logger.org.opensearch", "DEBUG", Some(("edgewit", At::DEBUG)))]
#[case::ours("logger.edgewit", "off", Some(("edgewit", At::OFF)))]
#[case::requests("logger.org.opensearch.http.HttpTracer", "trace", Some(("edgewit::logging::requests", At::TRACE)))]
#[case::http("logger.org.opensearch.http", "ALL", Some(("edgewit::logging::requests", At::TRACE)))]
#[case::module("logger.edgewit.insights.history", "Fatal", Some(("edgewit::insights::history", At::ERROR)))]
#[case::other_crate("logger.edgewit_core.engine", "error", Some(("edgewit_core::engine", At::ERROR)))]
#[case::info("logger.edgewit", "info", Some(("edgewit", At::INFO)))]
#[case::no_level("logger.edgewit", "loud", None)]
#[case::unknown("logger.org.opensearch.index", "info", None)]
#[case::nothing("logger.", "info", None)]
#[case::another_setting("search.max_buckets", "info", None)]
fn a_setting_is_for_a_part_of_the_server(
    #[case] name: &str,
    #[case] value: &str,
    #[case] expected: Option<(&str, At)>,
) {
    let expected = expected.map(|(target, level)| (target.to_owned(), level));
    assert_eq!(read(name, value), expected);
}

#[rstest]
#[case::level("logger._root", json!("info"), Ok(json!("info")))]
#[case::removed("logger._root", json!(null), Ok(json!(null)))]
#[case::no_level("logger._root", json!("x"), Err("Unknown level constant [X]."))]
#[case::number("logger._root", json!(5), Err("Unknown level constant [5]."))]
#[case::blank("logger._root", json!(""), Err("Unknown level constant []."))]
#[case::at_start("logger.level", json!("info"), Err("transient setting [logger.level], not dynamically updateable"))]
#[case::at_start_removed("logger.level", json!(null), Err("transient setting [logger.level], not dynamically updateable"))]
#[case::unnamed("logger.", json!("info"), Err("transient setting [logger.], not recognized"))]
#[case::unknown("logger.a.b", json!("info"), Err("transient setting [logger.a.b], not recognized"))]
#[case::unknown_removed("logger.a.b", json!(null), Err("transient setting [logger.a.b], not recognized"))]
fn a_level_is_checked(
    #[case] name: &str,
    #[case] value: Value,
    #[case] expected: Result<Value, &str>,
) {
    let kept = check("transient", name, &value).map_err(|error| {
        let body = error.body();
        body["error"]["reason"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    });
    assert_eq!(kept, expected.map_err(str::to_owned));
}
