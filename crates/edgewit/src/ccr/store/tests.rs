use rstest::rstest;

use super::{Follower, Followers, Status, load, save};
use crate::ccr::settings::Own;

fn follower(cursor: Option<&str>, leader_visible: u64) -> Follower {
    Follower {
        leader_alias: "edge-1".to_owned(),
        leader_index: "logs".to_owned(),
        status: Status::Syncing,
        reason: "User initiated".to_owned(),
        cursor: cursor.map(str::to_owned),
        leader_visible,
        user: None,
        generation: 1,
        settings: Own::new(),
    }
}

#[rstest]
#[case::nothing_yet(None, 3, -3)]
#[case::plain_cursor(Some("4,5,6"), 3, 12)]
#[case::paged_cursor(Some("4~2,5,6"), 3, 12)]
fn follower_checkpoint_sums_the_last_seq_no_of_each_shard(
    #[case] cursor: Option<&str>,
    #[case] shards: u32,
    #[case] checkpoint: i64,
) {
    assert_eq!(follower(cursor, 0).follower_checkpoint(shards), checkpoint);
}

#[test]
fn leader_checkpoint_counts_like_the_follower() {
    assert_eq!(follower(None, 10).leader_checkpoint(1), 9);
}

#[test]
fn followers_survive_a_save_and_load() {
    let dir = tempfile::tempdir().expect("temp dir");
    assert_eq!(load(dir.path()).expect("no file"), Followers::new());
    let followers = Followers::from([("copy".to_owned(), follower(Some("3"), 3))]);
    save(dir.path(), &followers).expect("save");
    assert_eq!(load(dir.path()).expect("load"), followers);
}
