//! The bitmaps in Base64 were written by `RoaringBitmap` 1.3.0 for Java, the version that OpenSearch 3.10.1 has.

use rstest::rstest;

use super::{Bitmap, Unreadable, read::Source};

const EMPTY: &str = "OjAAAAAAAAA=";
const LISTED: &str = "OjAAAAQAAAAAAAEAAQAAAAMAAAD/fwAAKAAAACwAAAAuAAAAMAAAAAEABQBwEUAN//8=";
const NEGATIVE: &str = "OjAAAAMAAAAAAAAAAIAAAP//AAAgAAAAIgAAACQAAAAHAAAA//8=";
/// 10 to 4999 and 65530 to 65539 in runs, and 200000 alone.
const RUNS: &str = "OzACAAMAAIMTAQADAAMAAAACAAoAfRP6/wUAAQAAAAMAQA0=";
/// The same with 0 to 99 in each of three more parts, so that it says where the parts are.
const MORE_RUNS: &str = "OzAEAB8AAIMTAQADAAMAZAAEAGMABQBjAC0AAAA3AAAAPQAAAEcAAABNAAAAAgAKAH0T+v8FAAEAAAADAAIAAABjAEANAAABAAAAYwABAAAAYwA=";

/// The bytes that `text` is in Base64.
fn bytes(text: &str) -> Vec<u8> {
    let letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bare = text.trim_end_matches('=');
    let digits = bare.chars().map(|letter| letters.find(letter).unwrap());
    let bits: Vec<bool> = digits
        .flat_map(|digit| (0..6).rev().map(move |bit| digit >> bit & 1 == 1))
        .collect();
    let byte = |bits: &[bool]| bits.iter().fold(0, |byte, bit| byte << 1 | u8::from(*bit));
    bits.chunks_exact(8).map(byte).collect()
}

fn ints(text: &str) -> Bitmap {
    Bitmap::of_ints(&bytes(text)).unwrap()
}

#[rstest]
#[case::empty(EMPTY, &[])]
#[case::listed(LISTED, &[1, 5, 70_000, 200_000, 2_147_483_647])]
#[case::negative(NEGATIVE, &[7, -2_147_483_648, -1])]
fn a_bitmap_has_its_numbers(#[case] text: &str, #[case] numbers: &[i64]) {
    let bitmap = ints(text);

    assert_eq!(bitmap.iter().collect::<Vec<_>>(), numbers);
    assert_eq!(bitmap.len(), numbers.len() as u64);
    assert_eq!(bitmap.is_empty(), numbers.is_empty());
    assert!(numbers.iter().all(|number| bitmap.contains(*number)));
    for other in [
        0,
        2,
        70_001,
        131_072,
        2_147_483_648,
        4_294_967_295,
        -2,
        i64::MIN,
    ] {
        assert!(!bitmap.contains(other), "{other}");
    }
}

#[rstest]
#[case::few_parts(RUNS, &[])]
#[case::parts_with_places(MORE_RUNS, &[3, 4, 5])]
fn a_bitmap_has_ranges(#[case] text: &str, #[case] more: &[i64]) {
    let bitmap = ints(text);
    let more = more
        .iter()
        .flat_map(|part| part * 65_536..part * 65_536 + 100);
    let mut numbers: Vec<i64> = (10..5000).chain(65_530..65_540).chain(more).collect();
    numbers.push(200_000);
    numbers.sort_unstable();
    numbers.dedup();

    assert_eq!(bitmap.len(), numbers.len() as u64);
    assert_eq!(bitmap.iter().collect::<Vec<_>>(), numbers);
    for (number, is_there) in [
        (9, false),
        (10, true),
        (4999, true),
        (5000, false),
        (65_529, false),
        (65_540, false),
    ] {
        assert_eq!(bitmap.contains(number), is_there, "{number}");
    }
}

/// More than 4096 numbers of a part take a bit each.
#[test]
fn a_full_part_has_a_bit_for_each_number() {
    let mut given = [12_346_u32.to_le_bytes(), 1_u32.to_le_bytes()].concat();
    given.extend([2, 0, 0x87, 0x13]); // The part from 131072 on, with 5000 numbers.
    given.extend(16_u32.to_le_bytes());
    let mut bits = vec![0b1010_1010_u8; 1250];
    bits.resize(8192, 0);
    given.extend(bits);
    let bitmap = Bitmap::of_ints(&given).unwrap();

    let numbers: Vec<i64> = (131_073..141_072).step_by(2).collect();
    assert_eq!(bitmap.len(), 5000);
    assert_eq!(bitmap.iter().collect::<Vec<_>>(), numbers);
    assert!(bitmap.contains(131_073) && !bitmap.contains(131_072));
    assert!(bitmap.contains(141_071) && !bitmap.contains(141_073));
}

const LONGS: &str = "BQAAAAAAAAAAAAAAOjAAAAIAAAAAAAEAAQAAABgAAAAcAAAAAQADAHARAgAAADowAAABAAAAAAAAABAAAAAAAP///386MAAAAQAAAP//AAAQAAAA///+////OjAAAAEAAAAAAAAAEAAAAAAA/////zowAAABAAAA//8AABAAAAD//w==";

#[test]
fn a_bitmap_has_longs() {
    let bitmap = Bitmap::of_longs(&bytes(LONGS)).unwrap();

    let numbers = [1, 3, 70_000, 8_589_934_592, i64::MAX, -8_589_934_592, -1];
    assert_eq!(bitmap.iter().collect::<Vec<_>>(), numbers);
    assert!(numbers.iter().all(|number| bitmap.contains(*number)));
    assert!(
        ![0, 2, 4_294_967_297, i64::MIN, -2]
            .iter()
            .any(|number| bitmap.contains(*number))
    );
    assert!(Bitmap::of_longs(&[0; 8]).unwrap().is_empty());
}

#[rstest]
#[case::places(&[0xff; 0])]
#[case::other_bytes(&[1, 2, 3])]
fn what_follows_is_not_looked_at(#[case] more: &[u8]) {
    let mut given = bytes(LISTED);
    given.extend(more);

    assert_eq!(Bitmap::of_ints(&given), Ok(ints(LISTED)));
}

#[rstest]
#[case::listed(LISTED)]
#[case::runs(RUNS)]
#[case::runs_with_places(MORE_RUNS)]
fn a_bitmap_that_is_cut_is_refused(#[case] text: &str) {
    let whole = bytes(text);

    for end in 0..whole.len() {
        assert_eq!(
            Bitmap::of_ints(&whole[..end]),
            Err(Unreadable::Cut),
            "{end}"
        );
    }
}

#[test]
fn longs_that_are_cut_are_refused() {
    let whole = bytes(LONGS);

    for end in 0..whole.len() {
        assert_eq!(
            Bitmap::of_longs(&whole[..end]),
            Err(Unreadable::Cut),
            "{end}"
        );
    }
}

#[test]
fn other_bytes_are_refused() {
    let wrong = |why: &str| Err(Unreadable::Wrong(why.to_owned()));
    let many = [12_346_u32.to_le_bytes(), 65_537_u32.to_le_bytes()].concat();
    let read = |from| {
        super::read::Reader(&[1, 2, 3, 4])
            .ints(0, from)
            .map(|_| Bitmap::default())
    };

    assert_eq!(Bitmap::of_ints(&many), wrong("Size too large"));
    // One less is as many as there can be, and none of them follows.
    let most = [12_346_u32.to_le_bytes(), 65_536_u32.to_le_bytes()].concat();
    assert_eq!(Bitmap::of_ints(&most), Err(Unreadable::Cut));
    assert_eq!(
        read(Source::Buffer),
        wrong("I failed to find one of the right cookies. 67305985")
    );
    assert_eq!(
        read(Source::Stream),
        wrong("I failed to find a valid cookie.")
    );
}

/// Java reads the number of parts as a signed one, and none for one below 0.
#[test]
fn a_count_below_zero_is_none() {
    assert!(Bitmap::of_longs(&[0xff; 9]).unwrap().is_empty());
}
