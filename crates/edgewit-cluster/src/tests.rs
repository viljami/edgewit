use super::raft_id;

#[test]
fn raft_ids_are_stable_and_never_zero() {
    assert_eq!(raft_id("abc"), raft_id("abc"));
    assert_ne!(raft_id("abc"), raft_id("abd"));
    assert_ne!(raft_id(""), 0);
}
