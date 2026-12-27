use crate::error::{ErrorKind, IndexError};

#[test]
fn a_limit_passed_at_the_reduce_is_the_cause_of_a_failure_without_a_shard() {
    let error = IndexError::too_many_buckets(10, 11).at_reduce();
    assert_eq!(error.kind, ErrorKind::SearchPhaseExecutionException);
    assert_eq!(error.reason, "");
    assert_eq!(
        error.failure(),
        IndexError::too_many_buckets(10, 11).reason,
        "the reason is the limit's"
    );
}

#[test]
fn a_failure_that_names_its_shard_stays_as_it_is() {
    let error = IndexError::too_many_buckets(10, 11).on_shard("logs");
    assert_eq!(error.clone().at_reduce(), error);
    let other = IndexError::illegal_argument("no");
    assert_eq!(other.clone().at_reduce(), other);
    assert_eq!(other.failure(), "no");
}

#[test]
fn a_search_fails_for_the_innermost_error_of_opensearch() {
    let date = IndexError::parse("no date");
    let query = IndexError::of(ErrorKind::QueryShardException, "no query").rooted_in(date.clone());
    assert_eq!(query.on_shard("logs").failed_for(), Some(date));
}

#[test]
fn an_error_of_java_is_the_cause_of_itself() {
    let java = IndexError::illegal_argument("no");
    let failure = java.clone().on_shard("logs").failed_for().unwrap();
    assert_eq!((failure.kind, &failure.reason), (java.kind, &java.reason));
    assert_eq!(failure.detail.unwrap().caused_by, Some(java));
}

#[test]
fn only_a_search_fails_for_another_error() {
    let query = IndexError::of(ErrorKind::QueryShardException, "no query")
        .rooted_in(IndexError::parse("no date"));
    assert_eq!(query.failed_for(), None);
}
