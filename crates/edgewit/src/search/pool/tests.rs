use std::{sync::Arc, time::Duration};

use rstest::rstest;
use tokio::{sync::Barrier, task::JoinHandle, time::timeout};

use super::{Pool, Refused, Slot, default_size};

/// A pool of its own, for as long as the tests run.
fn pool(size: usize, queue_size: i64) -> &'static Pool {
    let pool = Box::leak(Box::new(Pool::new()));
    pool.configure("n1", size, queue_size);
    pool
}

/// A search that waits in the queue of `pool`.
async fn queued(pool: &'static Pool, waiting: u64) -> JoinHandle<Slot> {
    let search = tokio::spawn(pool.wait());
    while pool.stats()["queue"] != waiting {
        tokio::task::yield_now().await;
    }
    search
}

async fn soon<T>(future: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(5), future)
        .await
        .expect("in time")
}

#[tokio::test]
async fn as_many_searches_run_as_the_pool_has_threads() {
    let pool = pool(2, 0);
    let first = pool.enter().await.expect("a thread");
    let _second = pool.enter().await.expect("a thread");
    assert!(pool.enter().await.is_err());
    drop(first);
    assert!(pool.enter().await.is_ok());
}

#[tokio::test]
async fn a_search_past_the_queue_is_refused_with_opensearchs_words() {
    let pool = pool(1, 1);
    drop(pool.enter().await.expect("a thread"));
    let _running = pool.enter().await.expect("a thread");
    let _waiting = queued(pool, 1).await;
    let Err(Refused(reason)) = pool.enter().await else {
        panic!("the queue is full");
    };
    assert_eq!(
        reason,
        "rejected execution of org.opensearch.common.util.concurrent.TimedRunnable on \
         QueueResizableOpenSearchThreadPoolExecutor[name = n1/search, queue capacity = 1, \
         org.opensearch.common.util.concurrent.QueueResizableOpenSearchThreadPoolExecutor[Running, pool size = 1, \
         active threads = 1, queued tasks = 1, completed tasks = 1]]"
    );
    assert_eq!(pool.stats()["rejected"], 1);
}

#[tokio::test]
async fn searches_leave_the_queue_in_order() {
    let pool = pool(1, 10);
    let running = pool.enter().await.expect("a thread");
    let first = queued(pool, 1).await;
    let second = queued(pool, 2).await;
    drop(running);
    let first = soon(first).await.expect("no panic");
    assert!(!second.is_finished());
    drop(first);
    soon(second).await.expect("no panic");
}

#[tokio::test]
async fn a_search_whose_client_left_frees_its_place_in_the_queue() {
    let pool = pool(1, 1);
    let running = pool.enter().await.expect("a thread");
    let left = queued(pool, 1).await;
    left.abort();
    assert!(left.await.is_err());
    assert_eq!(pool.stats()["queue"], 0);
    let next = queued(pool, 1).await;
    drop(running);
    soon(next).await.expect("no panic");
}

#[tokio::test]
async fn a_client_that_leaves_as_its_turn_comes_loses_no_thread() {
    let pool = pool(1, 1);
    let running = pool.enter().await.expect("a thread");
    let left = queued(pool, 1).await;
    // The thread is handed over, and the task is stopped before it runs again.
    drop(running);
    left.abort();
    assert!(left.await.is_err());
    assert_eq!(pool.stats()["active"], 0);
    assert!(pool.enter().await.is_ok());
}

#[tokio::test]
async fn a_shard_search_of_another_node_waits_even_when_the_queue_is_full() {
    let pool = pool(1, 0);
    let running = pool.enter().await.expect("a thread");
    let shard = queued(pool, 1).await;
    assert!(pool.enter().await.is_err());
    drop(running);
    soon(shard).await.expect("no panic");
}

#[rstest]
#[case::no_queue(0, 0)]
#[case::one(1, 1)]
#[case::no_limit(-1, 5)]
#[tokio::test]
async fn a_changed_queue_size_takes_effect_at_once(#[case] size: i64, #[case] waiting: u64) {
    let pool = pool(1, 3);
    let _running = pool.enter().await.expect("a thread");
    pool.set_queue_size(Some(size));
    let mut searches = Vec::new();
    for n in 1..=waiting {
        searches.push(queued(pool, n).await);
    }
    assert_eq!(pool.is_full(), size >= 0);
    pool.set_queue_size(None);
    assert_eq!(pool.is_full(), waiting >= 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn many_searches_all_get_their_turn_and_never_more_run_than_threads() {
    let pool = pool(3, 1000);
    let start = Arc::new(Barrier::new(200));
    let searches: Vec<_> = (0..200)
        .map(|_| {
            let start = Arc::clone(&start);
            tokio::spawn(async move {
                start.wait().await;
                let slot = pool.enter().await.expect("a place in the queue");
                tokio::task::yield_now().await;
                drop(slot);
            })
        })
        .collect();
    for search in searches {
        soon(search).await.expect("no panic");
    }
    let stats = pool.stats();
    assert_eq!(stats["largest"], 3);
    assert_eq!(stats["completed"], 200);
    assert_eq!((&stats["active"], &stats["queue"]), (&0.into(), &0.into()));
    assert!(stats["total_wait_time_in_nanos"].as_u64() > Some(0));
}

#[rstest]
#[case(1, 2)]
#[case(4, 7)]
#[case(16, 25)]
fn the_default_size_is_opensearchs(#[case] cores: usize, #[case] size: usize) {
    assert_eq!(default_size(cores), size);
}
