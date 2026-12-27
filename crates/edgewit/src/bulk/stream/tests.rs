use std::time::Duration;

use axum::http::Uri;
use rstest::rstest;

use super::{When, is_stream, of_bulk_itself};
use crate::params::pairs;

const SECOND: Option<Duration> = Some(Duration::from_secs(1));

fn when(query: &str) -> Result<When, String> {
    let uri: Uri = format!("/_bulk/stream?{query}").parse().unwrap_or_default();
    When::parse(&pairs(&uri)).map_err(|refused| refused.reason().to_owned())
}

#[rstest]
#[case::at_once("", 1, None)]
#[case::several("batch_size=5", 5, None)]
#[case::after_a_while("batch_interval=1s", usize::MAX, SECOND)]
#[case::whichever_is_first("batch_interval=1s&batch_size=2", 2, SECOND)]
fn a_batch_is_written_by_size_and_time(
    #[case] query: &str,
    #[case] size: usize,
    #[case] interval: Option<Duration>,
) {
    assert_eq!(when(query), Ok(When { size, interval }));
}

#[rstest]
#[case::no_operation("batch_size=0", "The batch_size value should be non-negative [0].")]
#[case::fewer("batch_size=-3", "The batch_size value should be non-negative [-3].")]
#[case::no_number(
    "batch_size=x",
    "Failed to parse int parameter [batch_size] with value [x]"
)]
#[case::no_time(
    "batch_interval=0s",
    "The batch_interval value should be non-negative [0ms]."
)]
#[case::less(
    "batch_interval=-1",
    "The batch_interval value should be non-negative [-1ms]."
)]
#[case::no_unit(
    "batch_interval=x",
    "failed to parse setting [batch_interval] with value [x] as a time value: unit is missing or unrecognized"
)]
fn a_batch_without_an_end_is_refused(#[case] query: &str, #[case] reason: &str) {
    assert_eq!(when(query), Err(reason.to_owned()));
}

#[rstest]
#[case::all("/_bulk/stream", "/_bulk")]
#[case::index("/a/_bulk/stream/", "/a/_bulk")]
#[case::parameters(
    "/a/_bulk/stream?refresh=true&batch_size=2&filter_path=items&batch_interval=1s",
    "/a/_bulk?refresh=true&filter_path=items"
)]
#[case::only_its_own("/_bulk/stream?batch_size=2", "/_bulk")]
fn batches_go_to_bulk(#[case] stream: &str, #[case] bulk: &str) {
    let stream: Uri = stream.parse().unwrap_or_default();

    assert_eq!(of_bulk_itself(&stream).to_string(), bulk);
}

#[rstest]
#[case("/_bulk/stream", true)]
#[case("/a/_bulk/stream", true)]
#[case("/_bulk", false)]
#[case("/a/_bulk", false)]
#[case("/a/_doc/stream", false)]
#[case("/a/b/_bulk/stream", false)]
fn only_a_stream_has_no_end(#[case] path: &str, #[case] expected: bool) {
    assert_eq!(is_stream(path), expected);
}
