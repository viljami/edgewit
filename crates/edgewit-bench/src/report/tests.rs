use std::time::Duration;

use super::*;

fn timing(name: &str, millis: &[u64], total: &str) -> Timing {
    let mut latencies: Vec<Duration> = millis.iter().map(|&ms| Duration::from_millis(ms)).collect();
    latencies.sort();
    Timing {
        name: name.to_owned(),
        latencies,
        total: total.to_owned(),
    }
}

#[test]
fn percentiles_use_the_nearest_rank() {
    let timing = timing("t", &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10], "1 eq");
    assert_eq!(timing.percentile(50), Duration::from_millis(5));
    assert_eq!(timing.percentile(90), Duration::from_millis(9));
    assert_eq!(timing.percentile(100), Duration::from_millis(10));
    assert_eq!(
        Timing {
            latencies: Vec::new(),
            ..timing
        }
        .percentile(50),
        Duration::ZERO
    );
}

#[test]
fn report_compares_servers_side_by_side() {
    let run = |server: &str, ms: u64, total: &str| Run {
        server: server.to_owned(),
        docs: 1000,
        ingest: Duration::from_secs(2),
        rss_idle: Some(30 << 20),
        rss_after_ingest: Some(100 << 20),
        rss_after_searches: None,
        disk_bytes: Some(10 << 20),
        start: Some(Duration::from_millis(250)),
        timings: vec![timing("term", &[ms], total)],
        loads: Vec::new(),
    };
    let report = markdown(&[run("edgewit", 2, "5 eq"), run("opensearch", 6, "5 eq")]);
    assert!(
        report.contains("| edgewit | 1000 | 2.0 | 500 | 30 | 100 | – | 10 | 0.25 |"),
        "{report}"
    );
    assert!(
        report.contains("| term | 2.00 | 2.00 | 6.00 | 6.00 | 3.00× | yes |"),
        "{report}"
    );

    let differing = markdown(&[run("edgewit", 2, "5 eq"), run("opensearch", 6, "7 eq")]);
    assert!(
        differing.contains("edgewit: 5 eq, opensearch: 7 eq"),
        "{differing}"
    );
}

#[test]
fn load_runs_report_throughput_and_tail_latency() {
    let load = |clients: usize, millis: &[u64]| Load {
        clients,
        elapsed: Duration::from_secs(2),
        latencies: millis.iter().map(|&ms| Duration::from_millis(ms)).collect(),
        errors: 1,
    };
    let run = Run {
        server: "edgewit".to_owned(),
        loads: vec![load(1, &[1, 2, 3, 4]), load(4, &[5; 100])],
        ..Run::default()
    };
    let report = markdown(&[run]);
    assert!(
        report.contains("| 1 | edgewit | 2.0 | 2.00 | 4.00 | 1 |"),
        "{report}"
    );
    assert!(
        report.contains("| 4 | edgewit | 50.0 | 5.00 | 5.00 | 1 |"),
        "{report}"
    );
}

#[test]
fn no_load_runs_leave_the_table_out() {
    assert!(!markdown(&[Run::default()]).contains("Mixed load"));
}

#[test]
fn a_lower_bound_agrees_with_an_exact_count_above_it() {
    assert!(same_total("10000 gte", "20000 eq"));
    assert!(same_total("20000 eq", "10000 gte"));
    assert!(same_total("5 eq", "5 eq"));
    assert!(!same_total("10000 gte", "9999 eq"));
    assert!(!same_total("5 eq", "6 eq"));
    assert!(!same_total("error x", "5 eq"));
}

#[test]
fn failed_searches_show_no_latency() {
    let timing = |total: &str| Timing {
        name: "s".to_owned(),
        latencies: vec![Duration::from_millis(2)],
        total: total.to_owned(),
    };
    let run = |server: &str, total: &str| Run {
        server: server.to_owned(),
        timings: vec![timing(total)],
        ..Run::default()
    };
    let report = markdown(&[run("a", "5 eq"), run("b", "error parsing_exception")]);
    assert!(
        report.contains("| s | 2.00 | 2.00 | – | – | – | a: 5 eq, b: error parsing_exception |"),
        "{report}"
    );
}
