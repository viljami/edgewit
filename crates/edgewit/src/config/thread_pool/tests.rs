use rstest::rstest;

use crate::config::tests::load_env;

#[rstest]
#[case::edgewits(
    "EDGEWIT_THREAD_POOL__SEARCH__SIZE",
    "EDGEWIT_THREAD_POOL__SEARCH__QUEUE_SIZE"
)]
#[case::opensearchs("thread_pool.search.size", "thread_pool.search.queue_size")]
fn the_search_pool_comes_from_the_environment(#[case] size: &str, #[case] queue_size: &str) {
    let dir = ("EDGEWIT_DATA_DIR", "/tmp/x");
    let config = load_env(&[dir, (size, "3"), (queue_size, "-1")]).expect("valid");
    assert_eq!(config.thread_pool.search.size, 3);
    assert_eq!(config.thread_pool.search.queue_size, -1);

    let error = load_env(&[dir, (size, "0")]).expect_err("no thread");
    assert_eq!(
        error.to_string(),
        format!("invalid config: thread_pool.search.size (from {size}) = 0: must be at least 1")
    );
}
