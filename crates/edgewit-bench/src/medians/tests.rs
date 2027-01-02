use super::*;

/// A run in which everything took `millis`, or that many of its unit.
fn run(server: &str, millis: u64) -> Run {
    let latencies = vec![Duration::from_millis(millis); 4];
    Run {
        server: server.to_owned(),
        docs: 1000,
        ingest: Duration::from_secs(millis),
        rss_idle: Some(millis << 20),
        start: Some(Duration::from_millis(millis * 100)),
        timings: vec![Timing {
            name: "term".to_owned(),
            latencies: latencies.clone(),
            total: "1 eq".to_owned(),
        }],
        loads: vec![Load {
            clients: 4,
            elapsed: Duration::from_secs(millis),
            latencies,
            errors: 0,
        }],
        ..Run::default()
    }
}

#[test]
fn a_run_is_a_line_for_each_measure() {
    let lines = "server,measure,value
a,docs,1000
a,ingest s,2
a,rss idle,2097152
a,start s,0.2
a,search term total,1 eq
a,search term p50,0.002
a,search term p90,0.002
a,load 4 rate,2
a,load 4 errors,0
a,load 4 p50,0.002
a,load 4 p99,0.002
";
    assert_eq!(csv(&[run("a", 2)]), lines);
}

#[test]
fn servers_stand_side_by_side_with_their_medians() {
    let files = [(8, 1), (2, 5), (4, 4)].map(|(a, b)| csv(&[run("a", a), run("b", b)]));
    let report = markdown(&files).unwrap();
    for line in [
        "| a | 1000 | 4.0 | 250 | 4 | – | – | – | 0.40 |\n",
        "| term | 4.00 | 4.00 | 4.00 | 4.00 | 1.00× | yes |\n",
        "| 4 | a | 1.0 | 4.00 | 4.00 | 0 |\n",
        "| term | 8.00 / 2.00 / 4.00 | 1.00 / 5.00 / 4.00 |\n",
    ] {
        assert!(report.contains(line), "{line}\n{report}");
    }
}

#[test]
fn another_file_is_refused() {
    let refused = markdown(&["a,docs".to_owned()]);
    let why = "not a line of a comparison: a,docs".to_owned();
    assert_eq!(refused, Err(why));
}
