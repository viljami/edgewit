//! `requests_per_second` as Java reads it, and the parts of a job of another node. The compatibility tests have the rest.

use std::time::Duration;

use edgewit_core::progress::{Progress, Rate};
use rstest::rstest;
use serde_json::{Value, json};

use super::{NAME, rate, show};
use crate::tasks::{Deletion, Tasks};

fn given(value: &str) -> [(String, String); 1] {
    [(NAME.to_owned(), value.to_owned())]
}

#[rstest]
#[case::whole("20", 20.0)]
#[case::power("1e3", 1000.0)]
#[case::typed("1.5f", 1.5)]
#[case::blanks(" 5 ", 5.0)]
#[case::no_limit("-1.0", -1.0)]
#[case::infinite("Infinity", -1.0)]
#[case::fraction("0.1", 0.1)]
fn a_rate_is_read_and_shown_like_a_java_float(#[case] value: &str, #[case] shown: f64) {
    let progress = Progress::default();
    progress.pace().set(rate(&given(value)).unwrap().unwrap());
    let mut status = json!({});
    show(&progress, &mut status);
    let expected = json!({
        NAME: shown, "throttled_millis": 0, "throttled_until_millis": 0,
    });
    assert_eq!(status, expected);
}

#[rstest]
#[case::text("x", Some("For input string: \"x\""))]
#[case::empty("", Some("empty String"))]
#[case::zero("0", None)]
#[case::negative("-2", None)]
#[case::no_number("NaN", None)]
fn another_rate_is_refused(#[case] value: &str, #[case] cause: Option<&str>) {
    let refused = rate(&given(value)).unwrap_err().body()["error"].take();
    let reason =
        "[requests_per_second] must be a float greater than 0. Use -1 to disable throttling.";
    assert_eq!(refused["reason"], reason);
    let found = refused.pointer("/caused_by/reason").and_then(Value::as_str);
    assert_eq!(found, cause);
}

#[test]
fn a_wait_shows_its_time() {
    let progress = Progress::default();
    progress.pace().set(Rate::new(100.0).unwrap());
    progress.pace().wait_after(5);
    let mut status = json!({});
    show(&progress, &mut status);
    let waited = Duration::from_millis(status["throttled_millis"].as_u64().unwrap());
    assert!((49..=50).contains(&waited.as_millis()), "{status}");
}

#[test]
fn a_new_rate_reaches_only_the_running_jobs_that_are_meant() {
    let tasks = Tasks::new("node-a");
    let start = |parent: Option<&str>| {
        let parent = parent.map(str::to_owned);
        tasks.start_under("indices:data/write/reindex", String::new(), true, parent)
    };
    let [part, other, done] = [Some("node-b:1"), Some("node-b:2"), Some("node-b:1")].map(start);
    tasks.finish(done.id, Some(Ok(json!({}))));

    let half = Rate::new(0.5).unwrap();
    let found = tasks.rethrottle(half, |_, parent| parent == Some("node-b:1"));

    assert_eq!(found.keys().copied().collect::<Vec<_>>(), [part.id]);
    assert_eq!(found[&part.id]["status"][NAME], 0.5);
    let rate = |started: super::super::Started| started.progress.unwrap().pace().throttle().rate;
    assert_eq!(rate(part), half);
    assert_eq!(rate(other), Rate::UNLIMITED);
}

#[test]
fn only_the_result_of_a_task_that_is_done_is_forgotten() {
    let tasks = Tasks::new("node-a");
    let id = tasks.start("a", String::new(), true).id;
    assert_eq!(tasks.delete(id), Deletion::Running);
    tasks.finish(id, Some(Ok(json!({}))));
    assert_eq!(tasks.delete(id), Deletion::Deleted);
    assert_eq!(tasks.delete(id), Deletion::Missing);
}
