use rstest::rstest;

use super::{
    cpu_ticks, load_average, machine_ticks, max_open_files, meminfo, percent, process_ticks,
    resident_bytes, uptime_ticks, virtual_bytes,
};

#[test]
fn meminfo_reads_memory_and_swap_in_bytes() {
    let text = "MemTotal:       16000 kB\nMemFree:         4000 kB\nMemAvailable:    9000 kB\nSwapTotal:  2000 kB\nSwapFree:  500 kB\n";
    assert_eq!(
        meminfo(text),
        Some(((16_000 * 1024, 4000 * 1024), (2000 * 1024, 500 * 1024)))
    );
}

#[test]
fn meminfo_without_swap_reports_none_and_without_memory_nothing() {
    assert_eq!(
        meminfo("MemTotal: 8 kB\nMemFree: 2 kB\n"),
        Some(((8192, 2048), (0, 0)))
    );
    assert_eq!(meminfo("SwapTotal: 8 kB\n"), None);
}

#[test]
fn load_average_takes_the_first_three_fields() {
    assert_eq!(
        load_average("1.32 0.44 0.25 2/301 1234\n"),
        Some([1.32, 0.44, 0.25])
    );
    assert_eq!(load_average("1.0 2.0"), None);
}

#[test]
fn cpu_ticks_count_idle_and_io_wait_as_not_busy() {
    let text = "cpu  10 1 5 80 4 0 0 0 0 0\ncpu0 5 0 2 40 2 0 0 0 0 0\n";
    assert_eq!(cpu_ticks(text), Some((16, 100)));
}

#[test]
fn process_ticks_skip_a_name_with_spaces_and_parentheses() {
    let mut fields: Vec<String> = (3..=22).map(|n| n.to_string()).collect();
    fields[14 - 3] = "70".to_owned();
    fields[15 - 3] = "30".to_owned();
    fields[22 - 3] = "5000".to_owned();
    let text = format!("42 (edge (wit) x) {} 23 24\n", fields.join(" "));
    assert_eq!(process_ticks(&text), Some((100, 5000)));
}

#[test]
fn uptime_reads_seconds_and_hundredths() {
    assert_eq!(uptime_ticks("1234.56 999.00\n"), Some(123_456));
}

#[test]
fn limits_give_the_soft_open_files_limit() {
    let text = "Limit                     Soft Limit           Hard Limit           Units\nMax open files            1048576              1048576              files\n";
    assert_eq!(max_open_files(text), Some(1_048_576));
}

#[test]
fn status_gives_the_virtual_size_in_bytes() {
    assert_eq!(
        virtual_bytes("Name:\tedgewit\nVmSize:\t  2048 kB\n"),
        Some(2048 * 1024)
    );
}

#[test]
fn status_gives_the_resident_size_in_bytes() {
    let status = "VmSize:\t  2048 kB\nVmRSS:\t  1000 kB\n";
    assert_eq!(resident_bytes(status), Some(1000 * 1024));
    assert_eq!(resident_bytes("VmSize:\t  2048 kB\n"), None);
}

#[rstest]
#[case::empty(0, 0, 0)]
#[case::rounds_half_up(1, 8, 13)]
#[case::rounds_down(1, 3, 33)]
#[case::whole(5, 5, 100)]
#[case::capped(7, 5, 100)]
fn percent_rounds_to_whole_percent(#[case] part: u64, #[case] whole: u64, #[case] expected: u64) {
    assert_eq!(percent(part, whole), expected);
}

#[test]
fn the_machine_has_been_busy() {
    let (busy, all) = machine_ticks().unwrap();
    assert!(0 < busy && busy < all);
}
