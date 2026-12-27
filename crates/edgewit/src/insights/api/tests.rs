use rstest::rstest;

use super::{Filter, Metric};

fn read(query: &str) -> Result<Filter, String> {
    let pairs = query.split('&').filter(|pair| !pair.is_empty());
    let pairs = pairs.map(|pair| pair.split_once('=').unwrap_or((pair, "")));
    let query: Vec<(String, String)> = pairs
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let reason = |body: serde_json::Value| {
        let reason = body["error"]["reason"].as_str();
        reason.unwrap_or_default().to_owned()
    };
    Filter::read("/p", &query).map_err(|error| reason(error.body()))
}

const DEFAULT: Filter = Filter {
    metric: Metric::Latency,
    times: None,
    id: None,
    is_whole: true,
    has_recommendations: false,
};

#[rstest]
#[case::nothing("", DEFAULT)]
#[case::cpu("type=cpu", Filter { metric: Metric::Cpu, ..DEFAULT })]
#[case::memory("type=memory", Filter { metric: Metric::Memory, ..DEFAULT })]
#[case::short("verbose=false", Filter { is_whole: false, ..DEFAULT })]
#[case::recommendations("recommendations=true", Filter { has_recommendations: true, ..DEFAULT })]
#[case::id("id=x", Filter { id: Some("x".to_owned()), ..DEFAULT })]
#[case::timeout("timeout=1s", DEFAULT)]
#[case::times(
    "from=1970-01-01T00:00:00.001Z&to=1970-01-01T01:00:00.002+01:00",
    Filter { times: Some((1, 2)), ..DEFAULT }
)]
#[case::one_time(
    "from=1970-01-01T00:00:00.001Z&to=1970-01-01T00:00:00.001Z",
    Filter { times: Some((1, 1)), ..DEFAULT }
)]
fn the_parameters_say(#[case] query: &str, #[case] filter: Filter) {
    assert_eq!(read(query), Ok(filter));
}

#[rstest]
#[case::metric("type=x", "request [/p] contains invalid metric type [x]")]
#[case::only_from(
    "from=1970-01-01T00:00:00Z",
    "request [/p] is missing one of the time parameters. Both must be provided"
)]
#[case::only_to(
    "to=1970-01-01T00:00:00Z",
    "request [/p] is missing one of the time parameters. Both must be provided"
)]
#[case::to(
    "from=1970-01-01T00:00:00Z&to=1970-01-01",
    "request [/p] contains invalid 'to' date format. Expected ISO8601 format string \
     (YYYY-MM-DD'T'HH:mm:ss.SSSZ): [1970-01-01]"
)]
#[case::from(
    "from=x&to=y",
    "request [/p] contains invalid 'from' date format. Expected ISO8601 format string \
     (YYYY-MM-DD'T'HH:mm:ss.SSSZ): [x]"
)]
#[case::order(
    "from=1970-01-02T00:00:00Z&to=1970-01-01T00:00:00Z",
    "request [/p] contains invalid time range. 'from' date [1970-01-02T00:00:00Z] must be before 'to' date \
     [1970-01-01T00:00:00Z]"
)]
#[case::boolean(
    "verbose=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::timeout(
    "timeout=x",
    "failed to parse setting [TopQueriesRequest.timeout] with value [x] as a time value: unit is missing or \
     unrecognized"
)]
fn the_parameters_cannot_be(#[case] query: &str, #[case] reason: &str) {
    assert_eq!(read(query), Err(reason.to_owned()));
}
