use rstest::rstest;

use super::{Step, apply};
use crate::ccr::settings::Own;
use crate::ccr::store::{Follower, Status};

fn follower(status: Status) -> Follower {
    Follower {
        leader_alias: "edge-1".to_owned(),
        leader_index: "logs".to_owned(),
        status,
        reason: "User initiated".to_owned(),
        cursor: Some("4".to_owned()),
        leader_visible: 9,
        user: None,
        generation: 1,
        settings: Own::new(),
    }
}

fn replayed(caught_up: bool) -> Step {
    Step::Replayed {
        next: "9".to_owned(),
        visible: 12,
        caught_up,
    }
}

#[rstest]
#[case::bootstrap_goes_on(
    Status::Bootstrapping,
    replayed(false),
    Status::Bootstrapping,
    Some("9")
)]
#[case::bootstrap_catches_up(Status::Bootstrapping, replayed(true), Status::Syncing, Some("9"))]
#[case::expired_starts_over(Status::Syncing, Step::Expired, Status::Bootstrapping, None)]
#[case::retry_changes_nothing(Status::Syncing, Step::Retry("down".to_owned()), Status::Syncing, Some("4"))]
fn a_step_moves_the_follower(
    #[case] status: Status,
    #[case] step: Step,
    #[case] after: Status,
    #[case] cursor: Option<&str>,
) {
    let mut follower = follower(status);
    apply(&mut follower, step);
    assert_eq!(
        (follower.status, follower.cursor.as_deref()),
        (after, cursor)
    );
}

#[test]
fn a_failure_it_cannot_get_past_pauses_with_its_reason() {
    let mut follower = follower(Status::Syncing);
    apply(
        &mut follower,
        Step::Pause("AutoPaused: no such index [logs]".to_owned()),
    );
    assert_eq!(
        (follower.status, follower.reason.as_str()),
        (Status::Paused, "AutoPaused: no such index [logs]")
    );
}
