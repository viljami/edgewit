use std::time::Duration;

use rstest::rstest;
use tracing::Level;

use super::Search;

const COUNTED: Search<'_> = Search {
    took: Duration::from_micros(7300),
    total: Some((2, false)),
    search_type: "QUERY_THEN_FETCH",
    shards: [4, 3, 0, 1],
    indices: "logs,more*",
    source: b"{ \"query\": {\"match\": {\"a\": \"b c\"}} }",
    id: Some("me"),
};

#[rstest]
#[case::counted(
    COUNTED,
    "took[7.3ms], took_millis[7], phase_took_millis[{expand=0, query=7, fetch=0}], total_hits[2 hits], \
     search_type[QUERY_THEN_FETCH], shards[{total:4, successful:3, skipped:0, failed:1}], indices[logs, more*], \
     source[{\"query\":{\"match\":{\"a\":\"b c\"}}}], id[me]request_id[]"
)]
#[case::at_least(
    Search { total: Some((10_000, true)), indices: "", source: b"{}", id: None, ..COUNTED },
    "took[7.3ms], took_millis[7], phase_took_millis[{expand=0, query=7, fetch=0}], total_hits[10000+ hits], \
     search_type[QUERY_THEN_FETCH], shards[{total:4, successful:3, skipped:0, failed:1}], indices[], source[{}], \
     id[], request_id[]"
)]
#[case::not_counted(
    Search { total: None, source: b"{}", ..COUNTED },
    "took[7.3ms], took_millis[7], phase_took_millis[{expand=0, query=7, fetch=0}], \
     total_hits[-1]search_type[QUERY_THEN_FETCH], shards[{total:4, successful:3, skipped:0, failed:1}], \
     indices[logs, more*], source[{}], id[me]request_id[]"
)]
fn a_slow_search_is_told_in_the_words_of_opensearch(
    #[case] search: Search<'_>,
    #[case] said: &str,
) {
    let line = search.line(Level::INFO);
    assert_eq!((line.message.as_str(), line.level), (said, Level::INFO));
}
