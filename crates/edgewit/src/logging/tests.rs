use rstest::rstest;
use tracing::Level as At;

use super::logged;
use crate::config::Level;

/// The slow logs are written whatever `log.level` is, the rest only down to it.
#[rstest]
#[case::server_at_its_level("edgewit::serve", At::WARN, true)]
#[case::server_below_it("edgewit::serve", At::INFO, false)]
#[case::slow_search("index.search.slowlog.query", At::TRACE, true)]
#[case::slow_fetch("index.search.slowlog.fetch", At::DEBUG, true)]
#[case::slow_write("index.indexing.slowlog.index", At::INFO, true)]
fn what_is_logged_at_warn(#[case] target: &str, #[case] level: At, #[case] written: bool) {
    assert_eq!(logged(Level::Warn).would_enable(target, &level), written);
}
