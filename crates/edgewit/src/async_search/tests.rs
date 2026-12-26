use std::{
    collections::BTreeMap,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};

use edgewit_core::error::ErrorKind;
use edgewit_security::user::User;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Active, AsyncSearches, Outcome, Owner, State, node_of};

const DAY: Duration = Duration::from_secs(86_400);

fn searches() -> AsyncSearches {
    AsyncSearches {
        node: "n1".to_owned(),
        ..AsyncSearches::default()
    }
}

/// A search that runs, and its id.
fn running(searches: &AsyncSearches, keeps: bool) -> (String, Arc<Active>) {
    let search = Arc::new(Active::new(DAY, keeps, 3, Owner::default()));
    let id = searches.insert(Arc::clone(&search), 20).expect("an id");
    (id, search)
}

fn answer() -> Outcome {
    Outcome::Response(json!({"took": 1}))
}

fn error() -> Outcome {
    Outcome::Error(json!({"type": "x"}))
}

/// The counts that are not 0.
fn counts(searches: &AsyncSearches) -> Value {
    let mut counts = searches.stats();
    let fields = counts.as_object_mut().expect("counts");
    fields.retain(|_, count| *count != 0);
    counts
}

#[test]
fn an_id_names_its_node_and_no_other_text_does() {
    let (id, _) = running(&searches(), false);

    assert_eq!(node_of(&id).as_deref(), Some("n1"));
    assert!(
        id.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)),
        "{id} is a file name"
    );
    assert_eq!(node_of("abc"), None);
    assert_eq!(node_of("Zm9vQG4x"), None, "foo@n1");
}

#[rstest]
#[case::the_same(&["a", "b"], &["b", "a"], true)]
#[case::more(&["a"], &["a", "b"], true)]
#[case::one_of_two(&["a", "b"], &["a"], false)]
#[case::none_to_have(&[], &[], true)]
fn the_backend_roles_of_the_owner_admit(
    #[case] owner: &[&str],
    #[case] reader: &[&str],
    #[case] admitted: bool,
) {
    let user = |roles: &[&str]| User {
        name: "someone".to_owned(),
        backend_roles: roles.iter().map(|&role| role.to_owned()).collect(),
        attributes: BTreeMap::new(),
        security_roles: Vec::new(),
    };

    let owner = Owner::new(Some(&user(owner)));

    assert_eq!(owner.admits(Some(&user(reader))), admitted);
    assert!(owner.admits(None), "without security");
    assert!(Owner::new(None).admits(Some(&user(reader))));
}

#[test]
fn one_search_too_many_is_refused() {
    let searches = searches();
    running(&searches, false);
    let next = Arc::new(Active::new(DAY, false, 1, Owner::default()));

    let refused = searches.insert(next, 1).expect_err("one runs");

    assert_eq!(refused.kind, ErrorKind::RejectedExecutionException);
    assert_eq!(
        refused.reason,
        "Trying to create too many concurrent searches. Must be less than or equal to: [1]. This limit can be set by \
         changing the [plugins.asynchronous_search.node_concurrent_running_searches] settings."
    );
    assert_eq!(
        counts(&searches),
        json!({"submitted": 2, "initialized": 1, "running_current": 1, "rejected": 1})
    );
}

#[rstest]
#[case::an_answer(true, answer(), false, true)]
#[case::an_answer_not_to_keep(false, answer(), true, false)]
#[case::an_error(true, error(), false, false)]
#[case::an_error_to_keep(true, error(), true, true)]
#[case::an_error_not_to_keep(false, error(), true, false)]
#[tokio::test]
async fn a_result_is_kept_when_asked(
    #[case] keeps: bool,
    #[case] outcome: Outcome,
    #[case] keeps_failures: bool,
    #[case] kept: bool,
) {
    let searches = searches();
    let (id, search) = running(&searches, keeps);
    let failed = matches!(outcome, Outcome::Error(_));

    searches.finish(&id, outcome.clone(), &outcome, keeps_failures);

    let State::Done(shown, stays) = search.settled(DAY).await else {
        panic!("it is done");
    };
    assert_eq!((&*shown, stays), (&outcome, kept));
    assert!(searches.active(&id).is_none());
    let read = searches.kept.read(&id).expect("read");
    let read = read.map(|(about, outcome)| (about.started, about.expires, outcome));
    let whole = (search.started, search.expires.load(Relaxed), outcome);
    assert_eq!(read, kept.then_some(whole));
    let mut expected = json!({"submitted": 1, "initialized": 1});
    expected[if failed {
        "search_failed"
    } else {
        "search_completed"
    }] = 1.into();
    if kept {
        expected["persisted"] = 1.into();
    }
    assert_eq!(counts(&searches), expected);
}

#[test]
fn a_result_that_cannot_be_written_is_counted_and_gone() {
    let data = tempfile::tempdir().expect("a directory");
    let searches = AsyncSearches::load(data.path(), "n1").expect("searches");
    std::fs::write(data.path().join("async_searches"), "in the way").expect("a file");
    let (id, _) = running(&searches, true);

    searches.finish(&id, answer(), &answer(), false);

    assert!(searches.active(&id).is_none());
    assert!(searches.kept.about(&id).is_none());
    assert_eq!(searches.stats()["persist_failed"], 1);
    assert_eq!(searches.stats()["persisted"], 0);
}

#[tokio::test]
async fn a_deleted_search_stops_and_leaves_nothing() {
    let searches = searches();
    let (id, search) = running(&searches, true);
    let task = tokio::spawn(std::future::pending::<()>());
    search.runs_as(task.abort_handle());

    assert!(searches.cancel(&id));

    assert!(task.await.expect_err("aborted").is_cancelled());
    assert!(matches!(search.settled(DAY).await, State::Cancelled));
    // What it found meanwhile goes nowhere.
    searches.finish(&id, answer(), &answer(), false);
    assert!(searches.kept.about(&id).is_none());
    assert!(!searches.cancel(&id));
    assert_eq!(
        counts(&searches),
        json!({"submitted": 1, "initialized": 1, "cancelled": 1})
    );
}

#[tokio::test]
async fn a_search_deleted_before_its_task_is_known_stops() {
    let searches = searches();
    let (id, search) = running(&searches, false);
    searches.cancel(&id);
    let task = tokio::spawn(std::future::pending::<()>());

    search.runs_as(task.abort_handle());

    assert!(task.await.expect_err("aborted").is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn a_wait_ends_with_its_time_or_with_the_search() {
    let searches = searches();
    let (id, search) = running(&searches, false);

    assert!(matches!(
        search.settled(Duration::from_secs(1)).await,
        State::Running
    ));

    let wait = search.settled(DAY);
    let end = async { searches.finish(&id, answer(), &answer(), false) };
    let began = tokio::time::Instant::now();
    let (step, ()) = tokio::join!(wait, end);
    assert!(matches!(step, State::Done(..)));
    assert_eq!(began.elapsed(), Duration::ZERO);
}

#[test]
fn a_sweep_forgets_what_expired() {
    let searches = searches();
    let (short, search) = running(&searches, true);
    let (long, _) = running(&searches, true);
    let (kept, _) = running(&searches, true);
    searches.finish(&kept, answer(), &answer(), false);
    let expires = search.expires.load(Relaxed);
    searches.kept.extend(&kept, expires - 1).expect("extended");
    search.expires.store(expires - 1, Relaxed);

    let shown = |id: &str| searches.admits(id, None, expires - 1);
    assert_eq!(
        (shown(&short), shown(&long), shown(&kept)),
        (false, true, false),
        "before the sweep"
    );
    assert!(searches.admits(&kept, None, expires - 2));
    searches.sweep(expires - 1);

    assert!(searches.active(&short).is_none());
    assert!(searches.active(&long).is_some());
    assert!(searches.kept.about(&kept).is_none());
}

#[test]
fn a_running_search_shows_its_shards() {
    let (_, search) = running(&searches(), false);

    let mut partial = search.partial();

    assert!(partial["took"].is_u64());
    partial["took"] = 0.into();
    assert_eq!(
        partial,
        json!({
            "took": 0,
            "timed_out": false,
            "num_reduce_phases": 0,
            "_shards": {"total": 3, "successful": 0, "skipped": 0, "failed": 0},
            "hits": {"max_score": null, "hits": []},
        })
    );
}
