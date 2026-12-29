use std::time::Duration;

use super::{Key, Queue, Sending};

fn key(shard: u32, node: &str) -> Key {
    ("i".to_owned(), shard, node.to_owned())
}

#[test]
fn so_many_large_shards_are_sent_at_once() {
    let queue = Queue::default();
    assert!(queue.start(&key(0, "a"), true, 2));
    assert!(!queue.start(&key(0, "a"), true, 2), "it is on its way");
    assert!(queue.start(&key(1, "a"), true, 2));
    assert!(!queue.start(&key(2, "b"), true, 2));
    assert!(
        queue.start(&key(3, "b"), false, 2),
        "a small one never waits"
    );
    queue.end(&key(3, "b"), false);
    assert!(!queue.start(&key(2, "b"), true, 2));
    queue.end(&key(0, "a"), false);
    assert!(queue.start(&key(2, "b"), true, 2));
}

#[test]
fn a_node_without_room_is_left_alone_for_a_while() {
    let queue = Queue::default();
    assert!(queue.start(&key(0, "a"), true, 2));
    queue.end(&key(0, "a"), true);
    assert!(!queue.start(&key(0, "a"), true, 2));
    assert!(!queue.start(&key(1, "a"), true, 2));
    assert!(queue.start(&key(1, "b"), true, 2));
    assert!(
        queue.start(&key(2, "a"), false, 2),
        "a small one takes no room"
    );
}

#[tokio::test]
async fn the_end_of_a_large_shard_calls_the_next() {
    let queue = Queue::default();
    queue.start(&key(0, "a"), true, 1);
    queue.start(&key(1, "a"), false, 1);
    queue.end(&key(1, "a"), false);
    let short = Duration::from_millis(20);
    assert!(tokio::time::timeout(short, queue.freed()).await.is_err());
    queue.end(&key(0, "a"), false);
    assert!(tokio::time::timeout(short, queue.freed()).await.is_ok());
}

#[test]
fn a_copy_is_sent_parts_until_its_work_ends() {
    let sending = Sending::default();
    sending.during(&key(1, "a"), || {
        assert!(sending.has("i", 1, "a"));
        assert!(!sending.has("i", 0, "a"));
        assert!(!sending.has("i", 1, "b"));
    });
    assert!(!sending.has("i", 1, "a"));
}
