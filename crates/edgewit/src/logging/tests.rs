use rstest::rstest;
use tracing::{Level as At, level_filters::LevelFilter};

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
    assert_eq!(
        logged(Level::Warn, &Vec::new()).would_enable(target, &level),
        written
    );
}

#[rstest]
#[case::its_own("edgewit::insights::top", At::DEBUG, true)]
#[case::below_its_own("edgewit::insights::top", At::TRACE, false)]
#[case::the_rest("edgewit::serve", At::ERROR, true)]
#[case::the_rest_below("edgewit::serve", At::WARN, false)]
#[case::slow_search("index.search.slowlog.query", At::TRACE, true)]
fn what_is_logged_with_levels(#[case] target: &str, #[case] level: At, #[case] written: bool) {
    let levels = vec![
        ("edgewit::insights".to_owned(), LevelFilter::DEBUG),
        (String::new(), LevelFilter::TRACE),
        (String::new(), LevelFilter::ERROR),
    ];
    let logged = logged(Level::Warn, &levels);
    assert_eq!(logged.would_enable(target, &level), written);
}
