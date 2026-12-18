//! The stream every sidecar test runs: messages published in three parts, the sidecar `kill -9`ed in the first and
//! Edgewit in the second, and two messages Edgewit can never take. Every other message must arrive exactly once.

use std::time::Duration;

use serde_json::json;
use tokio::time::{Instant, sleep};

use crate::{edgewit::Edgewit, sidecar::Sidecar};

/// Valid messages, `n` from 0, in three parts of a thousand.
const PART: i64 = 1000;
const TOTAL: i64 = 3 * PART;
const DEADLINE: Duration = Duration::from_mins(3);

/// The message with number `n`.
fn message(n: i64, source: &str) -> Vec<u8> {
    json!({"n": n, "source": source}).to_string().into_bytes()
}

/// Two messages the sidecar must reject without stopping: not JSON, and a field the strict mapping refuses.
fn rejected() -> Vec<Vec<u8>> {
    vec![
        b"not json".to_vec(),
        br#"{"n": -1, "unmapped": true}"#.to_vec(),
    ]
}

fn part(index: i64, source: &str) -> Vec<Vec<u8>> {
    (index * PART..(index + 1) * PART)
        .map(|n| message(n, source))
        .collect()
}

/// Runs the stream through `edgewit-sidecar <source>` (configured by `env`) into `index`, publishing with `publish`,
/// and checks that every valid message is one document, written once.
pub async fn every_message_arrives_once(
    source: &str,
    edgewit: &Edgewit,
    index: &str,
    env: &[(&str, String)],
    mut publish: impl AsyncFnMut(Vec<Vec<u8>>),
) {
    let mut first = rejected();
    first.extend(part(0, source));
    // Published before the sidecar starts, so that it is still busy with them when it is killed.
    publish(first).await;
    let sidecar = &Sidecar::start(source, edgewit, index, env);
    let at_kill = wait_for(edgewit, index, sidecar, 100).await;
    sidecar.kill().await;
    assert!(
        at_kill < u64::try_from(PART).unwrap(),
        "the sidecar was killed after it had written all {at_kill} documents, not in the middle of the stream"
    );
    publish(part(1, source)).await;
    sidecar.restart().await;
    wait_for(edgewit, index, sidecar, 1500).await;
    edgewit.crash_and_restart().await;
    publish(part(2, source)).await;
    wait_for(edgewit, index, sidecar, TOTAL.try_into().unwrap()).await;
    // Anything delivered twice would show up now: give redeliveries time to arrive.
    sleep(Duration::from_secs(3)).await;
    let documents = edgewit.documents(index).await;
    let numbers: Vec<i64> = documents.values().map(|(n, _)| *n).collect();
    let mut sorted = numbers.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        (0..TOTAL).collect::<Vec<_>>(),
        "every valid message is one document"
    );
    let rewritten: Vec<_> = documents
        .iter()
        .filter(|(_, (_, version))| *version != 1)
        .collect();
    assert!(
        rewritten.is_empty(),
        "documents written more than once: {rewritten:?}"
    );
    assert_eq!(edgewit.count(index).await, Some(TOTAL.try_into().unwrap()));
}

/// Waits until `index` holds at least `count` documents, and returns how many it holds.
async fn wait_for(edgewit: &Edgewit, index: &str, sidecar: &Sidecar, count: u64) -> u64 {
    let started = Instant::now();
    loop {
        if let Some(found) = edgewit.count(index).await
            && found >= count
        {
            return found;
        }
        assert!(
            started.elapsed() < DEADLINE,
            "{index} did not reach {count} documents (now {:?})\n{}\n{}",
            edgewit.count(index).await,
            sidecar.logs(),
            edgewit.container.logs().await
        );
        sleep(Duration::from_millis(20)).await;
    }
}
