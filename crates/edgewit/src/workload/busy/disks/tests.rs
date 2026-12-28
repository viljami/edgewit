use rstest::rstest;

use super::*;

const STATS: &str = "   8       0 sda 1 2 3 4 5 6 7 8 0 1234 99 0 0 0 0 0 0
   8       1 sda1 1 2 3 4 5 6 7 8 0 77 99 0 0 0 0 0 0
 259       3 nvme0n1p1 1 2 3 4 5 6 7 8
";

#[rstest]
#[case::disk((8, 0), Some(1234))]
#[case::part((8, 1), Some(77))]
#[case::short_line((259, 3), None)]
#[case::other((0, 42), None)]
fn a_disk_is_found_by_its_numbers(#[case] device: Device, #[case] expected: Option<u64>) {
    assert_eq!(busy_in(STATS, device), expected);
}

#[rstest]
#[case::small(0x0801, (8, 1))]
#[case::large_major(0x1_0305, (259, 5))]
#[case::large_minor(0x1010_0800 - 0x1000_0000 + 0x23, (8, 0x123))]
#[case::largest((0xfffu64 << 8) | (1 << 44), (0x1fff, 0))]
fn device_numbers_are_split_as_linux_does(#[case] device: u64, #[case] expected: Device) {
    assert_eq!(numbers(device), expected);
}

#[test]
fn a_folder_is_on_a_device() {
    assert!(holding(Path::new("/proc")).is_some());
    assert_eq!(holding(Path::new("/proc/no/such/folder")), None);
}
