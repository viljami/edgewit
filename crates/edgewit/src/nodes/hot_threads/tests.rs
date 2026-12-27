use rstest::rstest;

use super::*;

fn asked(threads: i32, ignores_idle: bool) -> Asked {
    Asked {
        threads,
        interval: Duration::from_millis(500),
        ignores_idle,
        is_known: true,
    }
}

/// Threads by id and the milliseconds they ran.
fn threads(ran: &[(u32, u64)]) -> Vec<Thread> {
    let ran = ran.iter().map(|(id, busy)| Thread {
        id: *id,
        name: format!("t{id}"),
        busy: Duration::from_millis(*busy),
    });
    ran.collect()
}

#[rstest]
#[case::busiest_first(3, true, &[(3, 90), (1, 10), (4, 10)])]
#[case::as_many_as_asked(1, true, &[(3, 90)])]
#[case::idle_too(9, false, &[(3, 90), (1, 10), (4, 10), (2, 0)])]
#[case::none(0, true, &[])]
fn the_busiest_threads_of_an_interval(
    #[case] wanted: i32,
    #[case] ignores_idle: bool,
    #[case] expected: &[(u32, u64)],
) {
    let before = threads(&[(1, 5), (2, 700), (3, 0), (4, 1)]);
    // Thread 5 started meanwhile: nobody knows how long it ran in the interval.
    let after = threads(&[(1, 15), (2, 700), (3, 90), (4, 11), (5, 400)]);
    let busiest = threads::busiest(&before, &after, &asked(wanted, ignores_idle));
    assert_eq!(busiest, threads(expected));
}

#[test]
fn a_thread_is_shown_with_its_part_of_the_interval() {
    let text = shown(
        &asked(2, true),
        1_700_000_000_000,
        &threads(&[(7, 125), (8, 5)]),
    );
    let expected = "   Hot threads at 2023-11-14T22:13:20.000Z, interval=500ms, busiestThreads=2, ignoreIdleThreads=true:
   
   25.0% (125ms out of 500ms) cpu usage by thread 't7[7]'
   
    1.0% (5ms out of 500ms) cpu usage by thread 't8[8]'
";
    assert_eq!(text, expected);
}

#[test]
fn no_interval_has_no_parts() {
    let asked = Asked {
        interval: Duration::ZERO,
        ..asked(1, false)
    };
    let text = shown(&asked, 0, &threads(&[(7, 0)]));
    let line = text.lines().nth(2);
    assert_eq!(
        line,
        Some("    0.0% (0s out of 0s) cpu usage by thread 't7[7]'")
    );
}

#[test]
fn a_busy_thread_of_this_process_is_found() {
    let before = threads::list();
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(50) {
        std::hint::spin_loop();
    }
    let busiest = threads::busiest(&before, &threads::list(), &asked(100, true));
    let own = std::thread::current();
    let own: String = own.name().unwrap().chars().take(15).collect();
    assert!(
        busiest.iter().any(|thread| thread.name == own),
        "{busiest:?}"
    );
}

#[rstest]
#[case::nothing("", Ok(asked(3, true)))]
#[case::unknown_type("type=x", Ok(Asked { is_known: false, ..asked(3, true) }))]
#[case::wait(
    "type=wait",
    Err("Edgewit supports only [type=cpu] for hot threads, got [wait]")
)]
#[case::block(
    "type=block",
    Err("Edgewit supports only [type=cpu] for hot threads, got [block]")
)]
fn a_type_is_cpu(#[case] query: &str, #[case] expected: Result<Asked, &str>) {
    let pairs = query.split('&').filter_map(|pair| pair.split_once('='));
    let query: Vec<_> = pairs
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let read = Asked::read(&query);
    assert_eq!(
        read.as_ref().map_err(OpenSearchError::reason),
        expected.as_ref().map_err(|why| *why)
    );
}
