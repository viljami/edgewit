use super::*;
use crate::{Command, Member};

#[test]
fn a_new_directory_starts_from_the_empty_state() {
    let dir = tempfile::tempdir().unwrap();

    let machine = StateMachine::open(&dir.path().join("state")).unwrap();

    assert_eq!(*machine.current(), ClusterState::default());
    assert_eq!(**machine.subscribe().borrow(), ClusterState::default());
}

#[test]
fn reopening_loads_the_last_stored_state() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = ClusterState::default();
    state.apply(
        &Command::Join(Member {
            id: "a".to_owned(),
            roles: vec!["data".to_owned()],
            ..Member::default()
        }),
        7,
    );
    let stored = Stored {
        state: state.clone(),
        ..Stored::default()
    };
    write(dir.path(), STATE_FILE, &stored).unwrap();

    let machine = StateMachine::open(dir.path()).unwrap();

    assert_eq!(*machine.current(), state);
    assert_eq!(machine.current().version, 7);
}

#[tokio::test]
async fn a_state_that_comes_as_a_whole_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = StateMachine::open(dir.path()).unwrap();
    assert_eq!(machine.came(), (0, 0));
    let snapshot = machine.build_snapshot().await.unwrap();

    machine
        .install_snapshot(&snapshot.meta, snapshot.snapshot)
        .await
        .unwrap();

    assert_eq!(machine.came(), (1, 0));
}
