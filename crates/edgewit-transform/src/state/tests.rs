use rstest::rstest;
use serde_json::{Value, json};

use super::{Checkpoint, Checkpoints, News, State, Status, news};

fn at(indices: &[(&str, &str, &[Option<i64>])]) -> Checkpoints {
    let entry = |(name, uuid, shards): &(&str, &str, &[Option<i64>])| {
        let (uuid, shards) = ((*uuid).to_owned(), shards.to_vec());
        ((*name).to_owned(), Checkpoint { uuid, shards })
    };
    indices.iter().map(entry).collect()
}

fn state(status: Status) -> State {
    State {
        metadata_id: Some("m".to_owned()),
        status,
        ..State::default()
    }
}

#[test]
fn a_shard_with_a_higher_number_has_news() {
    let done = at(&[
        ("a", "1", &[Some(4), Some(2), None]),
        ("gone", "2", &[Some(1)]),
        ("made anew", "3", &[Some(9)]),
    ]);
    let newest = at(&[
        ("a", "1", &[Some(4), Some(5), None]),
        ("made anew", "4", &[Some(2)]),
        ("new", "5", &[Some(0), None]),
    ]);
    let of = |index, shard, after, until| News {
        index,
        shard,
        after,
        until,
    };
    assert_eq!(
        news(&done, &newest),
        [
            of("a", 1, Some(2), 5),
            of("made anew", 0, None, 2),
            of("new", 0, None, 0)
        ]
    );
}

#[test]
fn a_run_over_the_source_ends_with_what_it_covered() {
    let covered = at(&[("a", "1", &[Some(4)])]);
    let mut state = State {
        after_key: Some(json!({"k": "a"})),
        until: Some((covered.clone(), 5)),
        ..state(Status::Started)
    };
    state.finish(9);
    assert_eq!(state.status, Status::Started);
    assert_eq!((state.after_key, state.until), (None, None));
    assert_eq!((state.done, state.last_timestamp), (Some(covered), Some(5)));
    assert_eq!(state.last_updated_at, 9);
}

#[test]
fn a_run_that_does_not_go_on_is_finished() {
    let mut state = state(Status::Started);
    state.finish(9);
    assert_eq!((state.status, state.done), (Status::Finished, None));
}

#[rstest]
#[case(Status::Init, Status::Init)]
#[case(Status::Started, Status::Started)]
#[case(Status::Stopped, Status::Started)]
#[case(Status::Failed, Status::Started)]
#[case(Status::Finished, Status::Started)]
fn a_start_goes_on(#[case] before: Status, #[case] after: Status) {
    let mut state = state(before);
    state.failure_reason = Some("why".to_owned());
    state.start(9);
    assert_eq!(state.status, after);
    assert_eq!(state.failure_reason.is_none(), before != after);
}

#[rstest]
#[case(Status::Started, Status::Stopped)]
#[case(Status::Init, Status::Stopped)]
#[case(Status::Failed, Status::Failed)]
#[case(Status::Finished, Status::Finished)]
fn a_stop_keeps_how_it_ended(#[case] before: Status, #[case] after: Status) {
    let mut state = state(before);
    state.stop(9);
    assert_eq!((state.status, state.last_updated_at), (after, 9));
}

#[test]
fn a_transform_that_never_ran_has_no_state() {
    let mut state = State::default();
    state.start(9);
    state.stop(9);
    assert_eq!(state, State::default());
    let shown = json!({"metadata_id": null, "transform_metadata": null});
    assert_eq!(state.explain("t", None), shown);
}

fn shown(state: &State, newest: Option<&Checkpoints>) -> Value {
    let mut shown = state.explain("t", newest);
    assert_eq!(shown["metadata_id"], "m");
    shown["transform_metadata"].take()
}

/// The shapes of OpenSearch 3.10.1.
#[test]
fn an_explanation_says_how_far_it_is() {
    let mut state = state(Status::Started);
    state.stats.pages_processed = 3;
    let counts = json!({
        "pages_processed": 3, "documents_processed": 0, "documents_indexed": 0,
        "index_time_in_millis": 0, "search_time_in_millis": 0,
    });
    let expected = json!({
        "transform_id": "t", "last_updated_at": 0, "status": "started", "failure_reason": null, "stats": counts,
    });
    assert_eq!(shown(&state, None), expected);
    state.after_key = Some(json!({"k": "a"}));
    assert_eq!(shown(&state, None)["after_key"], json!({"k": "a"}));
}

#[test]
fn an_explanation_counts_the_operations_to_come() {
    let newest = at(&[("a", "1", &[Some(7), Some(3)]), ("b", "2", &[Some(5)])]);
    let mut state = State {
        done: Some(at(&[
            ("a", "1", &[Some(4), Some(3)]),
            ("b", "old", &[Some(9)]),
        ])),
        last_timestamp: Some(8),
        ..state(Status::Started)
    };
    let behind = json!({"last_timestamp": 8, "documents_behind": {"a": 3, "b": 5}});
    assert_eq!(shown(&state, Some(&newest))["continuous_stats"], behind);
    state.fail("why".to_owned(), 9);
    let failed = shown(&state, Some(&newest));
    assert_eq!(failed["continuous_stats"], json!({"last_timestamp": 8}));
    assert_eq!(
        (&failed["status"], &failed["failure_reason"]),
        (&json!("failed"), &json!("why"))
    );
}
