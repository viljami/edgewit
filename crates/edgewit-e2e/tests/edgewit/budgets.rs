//! What the released image may use at most (spec §8a): memory at rest and with an index loaded, and the time of the common
//! searches. The limits are well above what a run needs, so that they catch a regression and not a busy machine.
//! The image's own size has its gate in the `image` job (spec C3).

use std::{
    fmt::Write as _,
    time::{Duration, Instant},
};

use edgewit_e2e::edgewit_image;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::single::Server;

const MB: u64 = 1 << 20;
const DOCUMENTS: usize = 200_000;

/// The memory the node holds resident, from its own cgroup: page cache that the kernel may drop is left out.
async fn resident(server: &Server) -> u64 {
    let read =
        "cat /sys/fs/cgroup/memory.stat 2>/dev/null || cat /sys/fs/cgroup/memory/memory.stat";
    let stat = server.container.exec(&["sh", "-c", read]).await;
    let value = |names: [&str; 2]| {
        let of = |line: &str| {
            let (key, value) = line.split_once(' ')?;
            names
                .contains(&key)
                .then(|| value.trim().parse::<u64>().ok())?
        };
        stat.lines().filter_map(of).max()
    };
    let anonymous = value(["anon", "total_rss"]).expect("anonymous memory");
    anonymous + value(["file_mapped", "total_mapped_file"]).expect("mapped files")
}

/// The time that half of 20 runs of `search` stay within, after 5 to warm up.
async fn median(server: &Server, search: &Value) -> Duration {
    let mut times = Vec::new();
    for run in 0..25 {
        let started = Instant::now();
        let path = "/logs/_search";
        server.ok(Method::POST, path, search.clone()).await;
        if run >= 5 {
            times.push(started.elapsed());
        }
    }
    times.sort_unstable();
    times[times.len() / 2]
}

#[tokio::test]
async fn memory_and_search_times_stay_within_their_limits() {
    let server = Server::start(&edgewit_image(), &[]).await;
    let idle = resident(&server).await;

    let mapping = json!({"mappings": {"properties": {
        "at": {"type": "date"},
        "host": {"type": "keyword"},
        "status": {"type": "integer"},
        "text": {"type": "text"},
    }}});
    server.ok(Method::PUT, "/logs", mapping).await;
    for part in 0..20 {
        let mut lines = String::new();
        for n in part * DOCUMENTS / 20..(part + 1) * DOCUMENTS / 20 {
            let _ = write!(
                lines,
                "{{\"index\":{{}}}}\n{{\"at\":{},\"host\":\"host-{}\",\"status\":{},\"text\":\"request w{} of user u{n}\"}}\n",
                1_700_000_000_000_u64 + n as u64 * 1000,
                n % 50,
                200 + n % 7,
                n % 1000,
            );
        }
        let (status, answer) = server.send(Method::POST, "/logs/_bulk", lines).await;
        assert_eq!((status, &answer["errors"]), (StatusCode::OK, &json!(false)));
    }
    server.ok(Method::POST, "/logs/_refresh", Value::Null).await;

    let mut over = Vec::new();
    for (name, search, most) in [
        ("one word", json!({"query": {"match": {"text": "w7"}}}), 50),
        (
            "a term and a range",
            json!({"query": {"bool": {"filter": [{"term": {"host": "host-3"}}, {"range": {"at": {"gte": 1_700_050_000_000_i64}}}]}}}),
            50,
        ),
        ("newest first", json!({"sort": [{"at": "desc"}]}), 50),
        (
            "terms",
            json!({"size": 0, "aggs": {"a": {"terms": {"field": "host"}}}}),
            50,
        ),
        (
            "by the hour",
            json!({"size": 0, "aggs": {"a": {"date_histogram": {"field": "at", "fixed_interval": "1h"}, "aggs": {"s": {"avg": {"field": "status"}}}}}}),
            50,
        ),
    ] {
        let took = median(&server, &search).await;
        println!("{name}: {took:?} of {most} ms");
        if took > Duration::from_millis(most) {
            over.push(format!("{name}: {took:?} is over {most} ms"));
        }
    }
    let loaded = resident(&server).await;
    for (name, used, most) in [("idle", idle, 32), ("loaded", loaded, 160)] {
        // In whole megabytes, so exactly the limit is within it.
        let used = used / MB;
        println!("{name}: {used} of {most} MB");
        if used > most {
            over.push(format!("{name}: {used} MB is over {most} MB"));
        }
    }
    assert!(over.is_empty(), "{over:#?}");
}
