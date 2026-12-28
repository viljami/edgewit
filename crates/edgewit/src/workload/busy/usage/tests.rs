use rstest::rstest;

use super::*;

/// A node that keeps only its last `looks` of each kind.
fn node(looks: u32) -> Usage {
    let mut usage = Usage::default();
    usage.resize(|name| {
        let every = if name == IO_WINDOW { 5000 } else { 500 };
        format!("{}ms", every * looks)
    });
    usage
}

#[rstest]
#[case::whole(30_000, 500, 60)]
#[case::part(1_200, 500, 2)]
#[case::shorter_than_one(100, 500, 1)]
#[case::none(0, 500, 1)]
fn a_window_holds_the_looks_that_fit(
    #[case] window: u128,
    #[case] every: u64,
    #[case] expected: usize,
) {
    assert_eq!(size(window, Duration::from_millis(every)), expected);
}

#[test]
fn a_use_is_known_once_its_window_is_full() {
    let mut usage = node(2);
    usage.cpu.note(40);
    usage.io.note(10);
    assert_eq!(usage.of(Resource::Cpu), None);
    usage.cpu.note(61);
    assert_eq!(usage.of(Resource::Cpu), Some(50.5));
    assert_eq!(usage.of(Resource::Io), None);
    usage.io.note(20);
    assert_eq!(usage.of(Resource::Io), Some(15.0));
}

#[test]
fn without_settings_thirty_seconds_of_the_processors_and_two_minutes_of_the_disk_count() {
    let mut usage = Usage::default();
    for _ in 0..59 {
        usage.cpu.note(1);
    }
    for _ in 0..23 {
        usage.io.note(1);
    }
    assert_eq!(
        (usage.of(Resource::Cpu), usage.of(Resource::Io)),
        (None, None)
    );
    usage.cpu.note(1);
    usage.io.note(1);
    let known = (usage.of(Resource::Cpu), usage.of(Resource::Io));
    assert_eq!(known, (Some(1.0), Some(1.0)));
}

#[test]
fn the_numbers_show_one_digit_after_the_point() {
    let mut usage = node(2);
    usage.at = 7;
    for (cpu, memory) in [(1, 50), (2, 51)] {
        assert_eq!(usage.stats("n1"), json!({}));
        usage.cpu.note(cpu);
        usage.memory.note(memory);
    }
    let shown = |io: &str| {
        json!({"n1": {
            "timestamp": 7,
            "cpu_utilization_percent": "1.5",
            "memory_utilization_percent": "50.5",
            "io_usage_stats": {"max_io_utilization_percent": io},
        }})
    };
    assert_eq!(usage.stats("n1"), shown("-1.0"));
    usage.io.note(3);
    usage.io.note(3);
    assert_eq!(usage.stats("n1"), shown("3.0"));
}

#[test]
fn the_first_look_only_starts_the_clock_of_the_processors() {
    let mut usage = node(1);
    usage.look(None);
    assert_eq!(usage.of(Resource::Cpu), None);
    assert!(usage.memory.is_full());
    std::thread::sleep(Duration::from_millis(20));
    usage.look(None);
    assert!(usage.of(Resource::Cpu).is_some());
    assert_eq!(usage.of(Resource::Io), None);
    assert!(usage.at > 0);
}

#[test]
fn every_tenth_look_is_at_the_disk() {
    let mut usage = node(1);
    // Busy since long before: how much of the time is counted from the second look on.
    let start = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    usage.disk = Some((start, 0));
    usage.look(None);
    assert_eq!(usage.disk, None);
    usage.disk = Some((start, 0));
    for _ in 0..9 {
        usage.look(None);
    }
    assert!(usage.disk.is_some());
    usage.look(None);
    assert_eq!(usage.disk, None);
}

#[rstest]
#[case::half(500, 1000, 50)]
#[case::longer_than_the_time(1010, 1000, 100)]
#[case::idle(0, 1000, 0)]
fn a_disk_is_busy_for_a_share_of_the_time(
    #[case] busy: u64,
    #[case] time: u64,
    #[case] expected: u64,
) {
    assert_eq!(share(busy, Duration::from_millis(time)), expected);
}
