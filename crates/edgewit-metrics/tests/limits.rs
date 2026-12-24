//! What one request may hold: a small one must not take a hundred times its size in memory.

use edgewit_metrics::{Tally, otlp, remote_write, wire::push_bytes};
use rstest::rstest;

const MOST_BYTES: usize = 256 * 1024;
const MOST_ENTRIES: usize = 1_000_000;

type Read = fn(&[u8]) -> Result<Tally, String>;

fn protobuf(request: &[u8]) -> Result<Tally, String> {
    otlp::from_protobuf(request, 1, &mut |_| Ok(()))
}

fn json(request: &[u8]) -> Result<Tally, String> {
    otlp::from_json(request, 1, &mut |_| Ok(()))
}

fn prometheus(request: &[u8]) -> Result<Tally, String> {
    remote_write::read(request, &mut |_| Ok(()))
}

/// A message with `inner` in the innermost of the fields `path`.
fn within(path: &[u64], inner: &[u8]) -> Vec<u8> {
    path.iter().rfold(inner.to_vec(), |message, &number| {
        let mut outer = Vec::new();
        push_bytes(&mut outer, number, &message);
        outer
    })
}

/// `bytes` of a field that no message has, whose number takes two bytes.
fn unknown(bytes: usize) -> Vec<u8> {
    let head = within(&[100], &vec![0; MOST_BYTES / 2]).len() - MOST_BYTES / 2;
    within(&[100], &vec![0; bytes - head])
}

#[rstest]
#[case::number(&[1, 2, 2, 5, 1], "a data point")]
#[case::sum(&[1, 2, 2, 7, 1], "a data point")]
#[case::histogram(&[1, 2, 2, 9, 1], "a data point")]
#[case::exponential(&[1, 2, 2, 10, 1], "a data point")]
#[case::summary(&[1, 2, 2, 11, 1], "a data point")]
fn a_data_point_has_a_size(#[case] path: &[u64], #[case] what: &str) {
    let request = |bytes| within(path, &unknown(bytes));
    assert!(protobuf(&request(MOST_BYTES)).is_ok());
    let refused = protobuf(&request(MOST_BYTES + 1)).unwrap_err();
    assert_eq!(refused, format!("{what} takes more than 262144 bytes"));
}

#[rstest]
#[case::request(protobuf, &[], "the request")]
#[case::resource(protobuf, &[1], "a resource")]
#[case::scope(protobuf, &[1, 2], "a scope")]
#[case::metric(protobuf, &[1, 2, 2], "a metric")]
#[case::kind_of_metric(protobuf, &[1, 2, 2, 5], "a metric")]
#[case::series(prometheus, &[1], "a series besides its samples")]
fn what_is_said_besides_a_list_has_a_size(
    #[case] read: Read,
    #[case] path: &[u64],
    #[case] what: &str,
) {
    // Two fields, each of which fits, and which count two bytes more than their contents.
    let request = |bytes: usize| {
        let mut message = within(&[100], &vec![0; MOST_BYTES / 2]);
        push_bytes(&mut message, 100, &vec![0; bytes - MOST_BYTES / 2 - 4]);
        within(path, &message)
    };
    assert_eq!(
        read(&request(MOST_BYTES)).unwrap_or_default().rejected,
        u64::from(path.len() == 3)
    );
    let refused = read(&request(MOST_BYTES + 1)).unwrap_err();
    assert_eq!(refused, format!("{what} takes more than 262144 bytes"));
}

#[rstest]
#[case::resources(protobuf, &[], 1)]
#[case::scopes(protobuf, &[1], 2)]
#[case::metrics(protobuf, &[1, 2], 2)]
#[case::points(protobuf, &[1, 2, 2, 5], 1)]
#[case::samples(prometheus, &[1], 2)]
#[case::native_histograms(prometheus, &[1], 4)]
fn a_list_has_a_length(#[case] read: Read, #[case] path: &[u64], #[case] number: u64) {
    let request = |entries| within(path, &within(&[number], &[]).repeat(entries));
    assert!(read(&request(MOST_ENTRIES)).is_ok());
    let refused = read(&request(MOST_ENTRIES + 1)).unwrap_err();
    assert_eq!(
        refused,
        "a list has more than 1000000 entries; send them in several requests"
    );
}

#[rstest]
#[case::resource(r#"{"resourceMetrics":[{"resource":@}]}"#, "a resource")]
#[case::scope(r#"{"resourceMetrics":[{"scopeMetrics":[{"scope":@}]}]}"#, "a scope")]
#[case::metadata(
    r#"{"resourceMetrics":[{"scopeMetrics":[{"metrics":[{"metadata":@}]}]}]}"#,
    "a metric"
)]
#[case::point(
    r#"{"resourceMetrics":[{"scopeMetrics":[{"metrics":[{"gauge":{"dataPoints":[@]}}]}]}]}"#,
    "a data point"
)]
fn a_message_in_json_has_a_size(#[case] request: &str, #[case] what: &str) {
    let (open, close) = if what == "a metric" {
        ("[", "]")
    } else {
        ("{", "}")
    };
    let request = |bytes| {
        let message = format!("{open}{}{close}", " ".repeat(bytes - 2));
        request.replace('@', &message)
    };
    assert!(json(request(MOST_BYTES).as_bytes()).is_ok());
    let refused = json(request(MOST_BYTES + 1).as_bytes()).unwrap_err();
    assert_eq!(refused, format!("{what} takes more than 262144 bytes"));
}

#[rstest]
#[case::resources(r#"{"resourceMetrics":[@]}"#)]
#[case::scopes(r#"{"resourceMetrics":[{"scopeMetrics":[@]}]}"#)]
#[case::metrics(r#"{"resourceMetrics":[{"scopeMetrics":[{"metrics":[@]}]}]}"#)]
#[case::points(
    r#"{"resourceMetrics":[{"scopeMetrics":[{"metrics":[{"gauge":{"dataPoints":[@]}}]}]}]}"#
)]
fn a_list_in_json_has_a_length(#[case] request: &str) {
    let request = |entries: usize| request.replace('@', &vec!["{}"; entries].join(","));
    assert!(json(request(MOST_ENTRIES).as_bytes()).is_ok());
    let refused = json(request(MOST_ENTRIES + 1).as_bytes()).unwrap_err();
    assert!(
        refused.contains("a list has more than 1000000 entries"),
        "{refused}"
    );
}

#[test]
fn an_aggregation_temporality_is_short() {
    let long = format!("[{}{{}}]", "{},".repeat(MOST_BYTES / 3));
    let request = format!(
        r#"{{"resourceMetrics":[{{"scopeMetrics":[{{"metrics":[{{"sum":{{"aggregationTemporality":{long}}}}}]}}]}}]}}"#
    );
    let refused = json(request.as_bytes()).unwrap_err();
    assert!(
        refused.contains("aggregationTemporality takes more than"),
        "{refused}"
    );
}

#[test]
fn what_is_no_list_is_refused() {
    let refused = json(br#"{"resourceMetrics":7}"#).unwrap_err();
    assert!(refused.contains("expected a list"), "{refused}");
}
