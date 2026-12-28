//! Several faults at once, picked at random: data nodes are killed and frozen while others still are, now and then all
//! three. Whatever the order, every copy ends with every write that was acknowledged, and all copies hold the same.
//! `FAULTS_SEED` repeats a run's choices, though not its timing; `FAULTS_WAVES` makes it longer.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use edgewit_cluster::client::Client;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::{task::JoinHandle, time::sleep};

use super::{Cluster, failover::signal};

const WRITERS: usize = 8;
/// How many documents a writer writes to in turn.
const DOCUMENTS: usize = 12;
const DATA_NODES: usize = 3;

/// How long a writer waits for an answer before it goes on; what it asked may still happen.
const PATIENCE: Duration = Duration::from_secs(4);

/// The indices, each with its shards and replicas: one with a copy on every data node, and one whose copies move to
/// other nodes when theirs are gone.
const INDICES: [(&str, u32, u32); 2] = [("everywhere", 1, 2), ("somewhere", 3, 1)];

/// How many faults overlap before the cluster gets time to heal.
const WAVE: u64 = 4;

/// The fewest writes the load must get acknowledged for the run to say anything.
const ENOUGH: usize = 100;

/// Numbers that look random and repeat for the same seed (`SplitMix64`).
struct Dice(u64);

impl Dice {
    fn below(&mut self, end: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % end
    }

    fn millis(&mut self, from: u64, to: u64) -> Duration {
        Duration::from_millis(from + self.below(to - from))
    }
}

/// The number `name` holds in the environment.
fn setting(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// Whether write `version` of a document deletes it.
fn deletes(version: u64) -> bool {
    version.is_multiple_of(5)
}

/// A number for each document, by index and id.
type Versions = BTreeMap<(String, String), u64>;

/// The last version of each document that was acknowledged, and how many writes were.
type Told = (Versions, usize);

/// Writes to its own documents, one write at a time. A document whose write was not acknowledged is not written again,
/// as that write may still happen.
async fn write(number: usize, nodes: Vec<SocketAddr>, stop: Arc<AtomicBool>) -> Told {
    let client = Client::new(None);
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let index = INDICES[number % INDICES.len()].0;
    let mut told = Versions::new();
    let mut count = 0;
    let mut documents: Vec<(String, u64)> = Vec::new();
    for turn in 0.. {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if documents.len() < DOCUMENTS {
            documents.push((format!("{number}-{turn}"), 0));
        }
        let at = turn % documents.len();
        let (id, version) = (documents[at].0.clone(), documents[at].1 + 1);
        let (method, body) = if deletes(version) {
            (Method::DELETE, String::new())
        } else {
            (Method::PUT, json!({ "n": version }).to_string())
        };
        let node = nodes[(turn + number) % nodes.len()].to_string();
        let path = format!("/{index}/_doc/{id}");
        let answer = client
            .send(&node, method, &path, &headers, body.into(), PATIENCE)
            .await;
        if answer
            .as_ref()
            .is_ok_and(|answer| answer.status.is_success())
        {
            told.insert((index.to_owned(), id), version);
            count += 1;
            documents[at].1 = version;
            continue;
        }
        if let Ok(answer) = answer {
            let (status, body) = (answer.status, String::from_utf8_lossy(&answer.body));
            assert!(
                status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS,
                "{path} {version}: {status} {body}"
            );
        }
        documents.swap_remove(at);
        sleep(Duration::from_millis(20)).await;
    }
    (told, count)
}

fn load(cluster: &Cluster, stop: &Arc<AtomicBool>) -> Vec<JoinHandle<Told>> {
    let nodes: Vec<SocketAddr> = cluster.nodes.iter().map(|node| node.http).collect();
    (0..WRITERS)
        .map(|number| tokio::spawn(write(number, nodes.clone(), Arc::clone(stop))))
        .collect()
}

/// What is wrong with a data node, until when.
enum Fault {
    Killed(Instant),
    Frozen(Instant),
}

/// `rounds` faults, each a moment after the one before, so they overlap; then every node is healthy.
async fn break_nodes(cluster: &mut Cluster, dice: &mut Dice, rounds: u64) {
    let started = Instant::now();
    let mut faults: [Option<Fault>; DATA_NODES] = [None, None, None];
    let mut left = rounds;
    while left > 0 || faults.iter().any(Option::is_some) {
        for (at, fault) in faults.iter_mut().enumerate() {
            match fault {
                Some(Fault::Killed(until)) if *until <= Instant::now() => cluster.restart(at),
                Some(Fault::Frozen(until)) if *until <= Instant::now() => {
                    signal(cluster, at, "CONT");
                }
                _ => continue,
            }
            *fault = None;
            eprintln!("{:?} n{} is back", started.elapsed(), at + 1);
        }
        if left > 0 {
            let at = usize::try_from(dice.below(3)).expect("a small number");
            // Past 5 seconds of silence a node counts as gone.
            let until = Instant::now() + dice.millis(100, 9000);
            if faults[at].is_none() {
                left -= 1;
                let kill = dice.below(2) == 0;
                eprintln!(
                    "{:?} n{} {} for {:?}",
                    started.elapsed(),
                    at + 1,
                    if kill { "killed" } else { "frozen" },
                    until - Instant::now()
                );
                faults[at] = Some(if kill {
                    cluster.stop(at).await;
                    Fault::Killed(until)
                } else {
                    signal(cluster, at, "STOP");
                    Fault::Frozen(until)
                });
            }
        }
        sleep(dice.millis(50, 2500)).await;
    }
}

/// The version of every document of `index` that the copies `preference` names hold, asked through node `at`.
async fn held(cluster: &Cluster, at: usize, index: &str, preference: &str) -> Versions {
    let path = format!("/{index}/_search?preference={preference}");
    let body = r#"{"size":10000}"#;
    let (status, found) = cluster.call(at, Method::POST, &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["_shards"]["failed"], 0, "{found}");
    let hits = found["hits"]["hits"].as_array().expect("hits");
    hits.iter()
        .map(|hit| {
            let id = hit["_id"].as_str().expect("an id").to_owned();
            let version = hit["_source"]["n"].as_u64().expect("a version");
            ((index.to_owned(), id), version)
        })
        .collect()
}

/// The acknowledged writes to `index` that `held` lacks. The write after the last acknowledged one may have happened.
fn lost(index: &str, held: &Versions, told: &Versions) -> Vec<String> {
    told.iter()
        .filter(|((of, _), _)| of == index)
        .filter(|&(document, &version)| match held.get(document) {
            Some(&held) => held != version && held != version + 1,
            None => !deletes(version) && !deletes(version + 1),
        })
        .map(|(document, version)| {
            let held = held.get(document);
            format!("{document:?}: acknowledged {version}, held {held:?}")
        })
        .collect()
}

/// Every copy of every index holds what the writers were `told`, and all hold the same.
async fn check(cluster: &Cluster, told: &Versions) {
    for (index, _, replicas) in INDICES {
        let copies = if replicas == 2 {
            [(0, "_only_local"), (1, "_only_local"), (2, "_only_local")].to_vec()
        } else {
            [(0, "_primary"), (0, "_replica")].to_vec()
        };
        let mut first = None;
        for (at, preference) in copies {
            let held = held(cluster, at, index, preference).await;
            let lost = lost(index, &held, told);
            if !lost.is_empty() {
                let path = "/_cat/segment_replication?v";
                let lags = cluster.try_call(at, Method::GET, path, None).await;
                panic!(
                    "{index} {preference} of n{}: {lost:?}\n{lags:?}\n{}",
                    at + 1,
                    cluster.logs_end()
                );
            }
            let first = first.get_or_insert_with(|| held.clone());
            assert_eq!(*first, held, "{index} {preference} of n{}", at + 1);
        }
    }
}

fn index(replication: &str, shards: u32, replicas: u32) -> Value {
    json!({
        "settings": {"number_of_shards": shards, "number_of_replicas": replicas, "replication": {"type": replication},
            "unassigned": {"node_left": {"delayed_timeout": "0"}}},
        "mappings": {"properties": {"n": {"type": "long"}}}
    })
}

#[rstest]
#[case::document_replication("DOCUMENT")]
#[case::segment_replication("SEGMENT")]
#[tokio::test(flavor = "multi_thread")]
async fn overlapping_faults_lose_no_acknowledged_write(#[case] replication: &str) {
    let clock = SystemTime::now().duration_since(UNIX_EPOCH);
    let seed = setting("FAULTS_SEED")
        .unwrap_or_else(|| u64::from(clock.expect("a clock past 1970").subsec_nanos()));
    eprintln!("FAULTS_SEED={seed}");
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    // A machine short of disk space would leave replicas unassigned.
    let settings = r#"{"persistent":{"cluster.routing.allocation.disk.threshold_enabled":false}}"#;
    cluster
        .call(
            coordinator,
            Method::PUT,
            "/_cluster/settings",
            Some(settings),
        )
        .await;
    for (name, shards, replicas) in INDICES {
        let body = index(replication, shards, replicas).to_string();
        let path = format!("/{name}");
        let (status, created) = cluster
            .call(coordinator, Method::PUT, &path, Some(&body))
            .await;
        assert_eq!(status, StatusCode::OK, "{created}");
    }
    let green = |health: &Value| health["status"] == "green" && health["number_of_nodes"] == 4;
    cluster.wait(coordinator, "/_cluster/health", green).await;

    let stop = Arc::new(AtomicBool::new(false));
    let writers = load(&cluster, &stop);
    let mut dice = Dice(seed);
    for _ in 0..setting("FAULTS_WAVES").unwrap_or(2) {
        break_nodes(&mut cluster, &mut dice, WAVE).await;
        cluster.wait(coordinator, "/_cluster/health", green).await;
        sleep(Duration::from_secs(1)).await;
    }
    stop.store(true, Ordering::Relaxed);
    let (mut told, mut count) = Told::default();
    for writer in writers {
        let (last, acknowledged) = writer.await.expect("a writer failed");
        told.extend(last);
        count += acknowledged;
    }
    eprintln!("{count} writes acknowledged");

    // Later than any write that was given up on.
    sleep(PATIENCE).await;
    for at in 0..DATA_NODES {
        cluster.wait(at, "/_cluster/health", green).await;
    }
    cluster
        .call(coordinator, Method::POST, "/_refresh", None)
        .await;
    check(&cluster, &told).await;
    assert!(count >= ENOUGH, "only {count} writes were acknowledged");
}
